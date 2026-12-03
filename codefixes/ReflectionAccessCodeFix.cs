using System.Collections.Immutable;
using System.Composition;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CodeActions;
using Microsoft.CodeAnalysis.CodeFixes;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace RugScan.CodeFixes;

[ExportCodeFixProvider(LanguageNames.CSharp, Name = nameof(ReflectionAccessCodeFix)), Shared]
public sealed class ReflectionAccessCodeFix : CodeFixProvider
{
    public override ImmutableArray<string> FixableDiagnosticIds => ImmutableArray.Create("RUG0007");

    public override FixAllProvider? GetFixAllProvider() => null;

    public override async Task RegisterCodeFixesAsync(CodeFixContext context)
    {
        var cancellation = context.CancellationToken;
        var root = await context.Document.GetSyntaxRootAsync(cancellation).ConfigureAwait(false);
        var model = await context.Document.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
        if (root is null || model is null)
        {
            return;
        }

        foreach (var diagnostic in context.Diagnostics)
        {
            var span = diagnostic.Location.SourceSpan;
            if (root.FindNode(span, getInnermostNodeForTie: true) is not InvocationExpressionSyntax access ||
                access.Span != span || CodeFixSafety.HasInteriorTrivia(access) ||
                !CodeFixSafety.IsValueContext(CodeFixSafety.Outermost(access)) ||
                access.FirstAncestorOrSelf<MemberDeclarationSyntax>() is not { } scope ||
                FindTypedAccess(model, access, cancellation) is not { } replacement)
            {
                continue;
            }

            var originalDiagnostics = CodeFixSafety.CompilerDiagnostics(model, scope.Span, cancellation).ToArray();
            if (originalDiagnostics.Any(diagnostic => diagnostic.Severity == DiagnosticSeverity.Error))
            {
                continue;
            }

            TypeSyntax resultType = SyntaxFactory.PredefinedType(SyntaxFactory.Token(SyntaxKind.ObjectKeyword));
            if ((model.GetNullableContext(access.SpanStart) & NullableContext.AnnotationsEnabled) != 0)
            {
                resultType = SyntaxFactory.NullableType(resultType);
            }

            // Keep the object result type of the original reflection call.
            var typed = SyntaxFactory.CastExpression(resultType, replacement.Expression).WithTriviaFrom(access);
            var annotation = new SyntaxAnnotation();
            var updatedScope = scope.ReplaceNode(access, typed).WithAdditionalAnnotations(annotation);
            var changedRoot = root.ReplaceNode(scope, updatedScope);
            var changed = context.Document.WithSyntaxRoot(changedRoot);
            var verifiedModel = await changed.GetSemanticModelAsync(cancellation).ConfigureAwait(false);
            var changedSpan = changedRoot.GetAnnotatedNodes(annotation).Single().Span;
            if (verifiedModel is null ||
                !originalDiagnostics.SequenceEqual(CodeFixSafety.CompilerDiagnostics(verifiedModel, changedSpan, cancellation)))
            {
                continue;
            }

            context.RegisterCodeFix(
                CodeAction.Create(replacement.Title, _ => Task.FromResult(changed), replacement.Title), diagnostic);
        }
    }

    private static (ExpressionSyntax Expression, string Title)? FindTypedAccess(
        SemanticModel model, InvocationExpressionSyntax access, CancellationToken cancellation)
    {
        var compilation = model.Compilation;
        if (model.GetOperation(access, cancellation) is not IInvocationOperation
            {
                Instance: IInvocationOperation
                {
                    Arguments.Length: 1,
                    Instance: ITypeOfOperation { TypeOperand: INamedTypeSymbol owner },
                } lookup,
            } reflection || CodeFixSafety.IsCapturedByCaller(reflection, compilation))
        {
            return null;
        }

        var (lookupName, reflectionType) = (reflection.TargetMethod.Name, reflection.Arguments.Length) switch
        {
            ("GetValue", 1) => ("GetProperty", "System.Reflection.PropertyInfo"),
            ("Invoke", 2) => ("GetMethod", "System.Reflection.MethodBase"),
            _ => (null, null),
        };
        if (reflectionType is null || lookup.TargetMethod.Name != lookupName ||
            !SymbolEqualityComparer.Default.Equals(reflection.TargetMethod.ContainingType,
                compilation.GetTypeByMetadataName(reflectionType)) ||
            !SymbolEqualityComparer.Default.Equals(lookup.TargetMethod.ContainingType,
                compilation.GetTypeByMetadataName("System.Type")) ||
            !SymbolEqualityComparer.Default.Equals(owner.ContainingAssembly, compilation.Assembly) ||
            owner.BaseType is not { SpecialType: SpecialType.System_Object } baseType ||
            lookup.Arguments[0].Value.ConstantValue is not { HasValue: true, Value: string name })
        {
            return null;
        }

        var receiverIndex = reflection.Arguments.Length == 1 || reflection.Arguments[0].Parameter?.Ordinal == 0 ? 0 : 1;
        if (reflection.Arguments[receiverIndex].Value is not IConversionOperation
            {
                IsImplicit: true,
                Conversion.IsReference: true,
                Operand: IInstanceReferenceOperation
                {
                    Syntax: ThisExpressionSyntax,
                    Type: { } receiverType,
                },
            } || !SymbolEqualityComparer.Default.Equals(owner, receiverType))
        {
            return null;
        }

        var candidates = owner.GetMembers(name);
        if (candidates.Length != 1)
        {
            return null;
        }

        var candidate = candidates[0];
        if (lookupName == "GetProperty" && FindAutoProperty(compilation, candidate, cancellation) is { } property)
        {
            return (ThisMember(property.Identifier), "Read the property directly");
        }
        if (lookupName == "GetMethod" && baseType.GetMembers(name).IsEmpty &&
            reflection.Arguments[1 - receiverIndex].Value.Syntax.IsKind(SyntaxKind.NullLiteralExpression) &&
            FindConstantMethod(compilation, candidate, cancellation) is { } method)
        {
            return (SyntaxFactory.InvocationExpression(ThisMember(method.Identifier)), "Call the method directly");
        }
        return null;
    }

    private static MemberAccessExpressionSyntax ThisMember(SyntaxToken identifier) =>
        SyntaxFactory.MemberAccessExpression(SyntaxKind.SimpleMemberAccessExpression,
            SyntaxFactory.ThisExpression(), SyntaxFactory.IdentifierName(identifier.WithoutTrivia()));

    private static PropertyDeclarationSyntax? FindAutoProperty(
        Compilation compilation, ISymbol candidate, CancellationToken cancellation)
    {
        if (candidate is not IPropertySymbol
            {
                IsStatic: false,
                Type.TypeKind: not TypeKind.Dynamic,
                GetMethod.DeclaredAccessibility: Accessibility.Public,
            } propertySymbol ||
            !compilation.ClassifyCommonConversion(propertySymbol.Type, compilation.GetSpecialType(SpecialType.System_Object)).IsImplicit)
        {
            return null;
        }

        // Reflective invocation wraps getter exceptions. A concrete automatic getter only reads its field.
        return CodeFixSafety.FindAutomaticProperty(propertySymbol, cancellation);
    }

    private static MethodDeclarationSyntax? FindConstantMethod(
        Compilation compilation, ISymbol candidate, CancellationToken cancellation)
    {
        if (candidate is not IMethodSymbol
            {
                MethodKind: MethodKind.Ordinary,
                DeclaredAccessibility: Accessibility.Public,
                IsStatic: false,
                IsVirtual: false,
                IsOverride: false,
                IsAbstract: false,
                IsExtern: false,
                IsAsync: false,
                IsGenericMethod: false,
                ReturnsVoid: false,
                RefKind: RefKind.None,
                Parameters.Length: 0,
                ReturnType: { TypeKind: not TypeKind.Dynamic, IsRefLikeType: false } returnType,
                DeclaringSyntaxReferences.Length: 1,
            } method ||
            !method.GetAttributes().IsEmpty ||
            !compilation.ClassifyCommonConversion(returnType, compilation.GetSpecialType(SpecialType.System_Object)).IsImplicit ||
            method.DeclaringSyntaxReferences[0].GetSyntax(cancellation) is not MethodDeclarationSyntax declaration ||
            compilation.GetSemanticModel(declaration.SyntaxTree).GetOperation(declaration, cancellation) is not
                IMethodBodyOperation body)
        {
            return null;
        }

        // A single constant return cannot throw a target exception that reflection would wrap.
        var operations = (body.ExpressionBody ?? body.BlockBody)?.Operations;
        return operations is { Length: 1 } &&
               operations.Value[0] is IReturnOperation
               {
                   ReturnedValue: { ConstantValue.HasValue: true } value,
               } && value is not IConversionOperation { Conversion.IsUserDefined: true }
            ? declaration
            : null;
    }
}
