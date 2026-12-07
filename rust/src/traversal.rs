use super::{add, identifier, newline_len, style, Config, PendingFinding};
use std::borrow::Cow;
use std::collections::HashSet;
use std::num::NonZeroU16;
use tree_sitter::{Language, Node, TreeCursor};

pub struct Kinds {
    identifier: u16,
    method: u16,
    types: [u16; 5],
    this_keyword: u16,
    attribute_list: u16,
    attribute: u16,
    if_statement: u16,
    lists: [u16; 2],
    attribute_arguments: u16,
    lambda: u16,
    anonymous: u16,
    local_function: u16,
    file_namespace: u16,
    global_statement: u16,
    invocation: u16,
    member: u16,
    qualified: u16,
    alias: u16,
    generic: u16,
    argument: u16,
    integer: u16,
    real: u16,
    comment: u16,
    alternative: NonZeroU16,
    body: NonZeroU16,
    alias_name: NonZeroU16,
    name: NonZeroU16,
    function: NonZeroU16,
    expression: NonZeroU16,
    arguments: NonZeroU16,
}

impl Kinds {
    pub fn new(language: &Language) -> Self {
        let kind = |name| language.id_for_node_kind(name, true);
        let field = |name| language.field_id_for_name(name).expect("C# grammar field");
        Self {
            identifier: kind("identifier"),
            method: kind("method_declaration"),
            types: [
                kind("class_declaration"),
                kind("struct_declaration"),
                kind("interface_declaration"),
                kind("record_declaration"),
                kind("union_declaration"),
            ],
            this_keyword: language.id_for_node_kind("this", false),
            attribute_list: kind("attribute_list"),
            attribute: kind("attribute"),
            if_statement: kind("if_statement"),
            lambda: kind("lambda_expression"),
            lists: [kind("argument_list"), kind("parameter_list")],
            attribute_arguments: kind("attribute_argument_list"),
            anonymous: kind("anonymous_method_expression"),
            local_function: kind("local_function_statement"),
            file_namespace: kind("file_scoped_namespace_declaration"),
            global_statement: kind("global_statement"),
            invocation: kind("invocation_expression"),
            member: kind("member_access_expression"),
            qualified: kind("qualified_name"),
            alias: kind("alias_qualified_name"),
            generic: kind("generic_name"),
            argument: kind("argument"),
            integer: kind("integer_literal"),
            real: kind("real_literal"),
            comment: kind("comment"),
            alternative: field("alternative"),
            body: field("body"),
            alias_name: field("alias"),
            name: field("name"),
            function: field("function"),
            expression: field("expression"),
            arguments: field("arguments"),
        }
    }
}

struct Method<'tree> {
    node: Node<'tree>,
    body: Node<'tree>,
    end: usize,
    name: Node<'tree>,
    is_test: bool,
    expected_exception: bool,
    assertion: bool,
    calls: Vec<Node<'tree>>,
}

struct Type<'tree, 'src> {
    node: Node<'tree>,
    assertions: HashSet<Cow<'src, str>>,
    tests: Vec<Method<'tree>>,
}

enum Scope<'tree> {
    Method(Method<'tree>),
    Reset(usize),
}

pub fn is_test_attribute(name: &[u8]) -> bool {
    matches!(
        name.strip_suffix(b"Attribute").unwrap_or(name),
        b"Fact"
            | b"Theory"
            | b"Test"
            | b"TestCase"
            | b"TestCaseSource"
            | b"TestMethod"
            | b"DataTestMethod"
            | b"UnityTest"
    )
}

pub fn scan(
    root: Node,
    src: &[u8],
    source_len: usize,
    kinds: &Kinds,
    config: &Config,
    show_suppressed: bool,
) -> Vec<PendingFinding> {
    let mut findings = Vec::new();
    let mut scopes = Vec::new();
    let mut types = Vec::new();
    let mut depth = 0;
    let incomplete = root.has_error();
    let trailing_else_if = super::recovery::trailing_else_if(root, src);
    let mut file_namespace = false;
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let kind = analysis_kind(node, kinds, file_namespace);
        if node.is_named() {
            if kind == kinds.file_namespace {
                file_namespace = true;
            } else if kinds.types.contains(&kind) {
                types.push(Type {
                    node,
                    assertions: HashSet::new(),
                    tests: Vec::new(),
                });
            } else if kind == kinds.lambda
                || kind == kinds.anonymous
                || kind == kinds.local_function
            {
                scopes.push(Scope::Reset(depth));
                depth = 0;
            } else if kind == kinds.if_statement {
                if depth + 1 > 2 && (!incomplete || !inside_skipped_member(node, src)) {
                    add(
                        &mut findings,
                        node,
                        "RUG0013",
                        format!("if nesting depth {} exceeds 2; return early", depth + 1),
                    );
                }
                if node.child_by_field_id(kinds.alternative.get()).is_none() {
                    depth += 1;
                }
                if style::can_use_guard_clause(node, src)
                    && trailing_else_if.is_none_or(|branch| {
                        node.parent().and_then(|block| block.parent()) != Some(branch)
                    })
                {
                    add(
                        &mut findings,
                        node,
                        "RUG0015",
                        "use a guard clause to reduce nesting".to_owned(),
                    );
                }
            } else if kind == kinds.alias && !node.has_error() && node.end_byte() <= source_len {
                if let Some(alias) = node.child_by_field_id(kinds.alias_name.get()) {
                    if &src[alias.byte_range()] == b"global"
                        && (!incomplete || !using_after_unterminated_extern_alias(node))
                    {
                        add(
                            &mut findings,
                            alias,
                            "RUG0017",
                            "use a namespace or type name without global::".to_owned(),
                        );
                    }
                }
            } else if kinds.lists.contains(&kind) || kind == kinds.attribute_arguments {
                if node.end_byte() <= source_len
                    && style::fits_on_one_line(node, &src[..source_len])
                {
                    let (rule, message) = if kind == kinds.attribute_arguments {
                        (
                            "RUG0018",
                            "keep these attribute arguments on one line (120 columns)",
                        )
                    } else {
                        ("RUG0016", "keep this list on one line (120 columns)")
                    };
                    add(&mut findings, node, rule, message.to_owned());
                }
            } else if kind == kinds.method {
                if trailing_else_if == Some(node) {
                    depth += 1;
                } else if let (Some(body), Some(name)) = (
                    node.child_by_field_id(kinds.body.get()),
                    node.child_by_field_id(kinds.name.get()),
                ) {
                    let unexpanded = types.last().is_some_and(|scope| {
                        super::recovery::is_unexpanded_class(scope.node, src)
                            && node.parent().and_then(|parent| parent.parent()) == Some(scope.node)
                    });
                    if !unexpanded {
                        scopes.push(Scope::Method(Method {
                            node,
                            body,
                            end: body.end_byte(),
                            name,
                            is_test: false,
                            expected_exception: false,
                            assertion: false,
                            calls: Vec::new(),
                        }));
                    }
                }
            } else if kind == kinds.attribute {
                if let Some(parent) = node
                    .parent()
                    .filter(|parent| parent.kind_id() == kinds.attribute_list)
                {
                    if let Some(method_node) = parent.parent() {
                        if let Some(method) =
                            scopes.iter_mut().rev().find_map(|scope| match scope {
                                Scope::Method(method) if method.node == method_node => Some(method),
                                _ => None,
                            })
                        {
                            if let Some(name) = node
                                .child_by_field_id(kinds.name.get())
                                .and_then(|name| last_identifier(name, kinds))
                            {
                                let name = identifier(name, src);
                                method.is_test |= is_test_attribute(name.as_bytes());
                                method.expected_exception |= matches!(
                                    name.as_ref(),
                                    "ExpectedException" | "ExpectedExceptionAttribute"
                                );
                            }
                        }
                    }
                }
            }
            if let Some(block) = incomplete
                .then(|| super::recovery::block_closed_by_pattern_error(node, src))
                .flatten()
            {
                if let Some(Scope::Method(method)) = scopes
                    .iter_mut()
                    .rev()
                    .find(|scope| matches!(scope, Scope::Method(method) if method.body == block))
                {
                    method.end = method.end.min(node.end_byte() - 1);
                }
            }
            let existing_name = kind == kinds.identifier && node.end_byte() <= source_len;
            let existing_call = kind == kinds.invocation
                && (node.end_byte() <= source_len
                    || node
                        .child_by_field_id(kinds.function.get())
                        .is_some_and(|name| name.end_byte() <= source_len))
                && (!incomplete
                    || node.parent().is_none_or(|parent| {
                        !super::recovery::has_invalid_lambda_initializer(parent, src)
                    }));
            if existing_name || existing_call {
                for scope in &mut scopes {
                    let Scope::Method(method) = scope else {
                        continue;
                    };
                    if node.start_byte() < method.body.start_byte() || node.end_byte() > method.end
                    {
                        continue;
                    }
                    if kind == kinds.identifier {
                        if !method.assertion {
                            let token = identifier(node, src);
                            method.assertion = token.ends_with("Assert")
                                || token.starts_with("Should")
                                || token.starts_with("Verify")
                                || token.starts_with("Assert")
                                || matches!(
                                    token.as_ref(),
                                    "Received"
                                        | "DidNotReceive"
                                        | "ReceivedWithAnyArgs"
                                        | "DidNotReceiveWithAnyArgs"
                                );
                        }
                    } else {
                        if !method.assertion {
                            method.assertion = configured_assertion(node, src, kinds, config);
                            if method.is_test && !method.assertion {
                                if let Some(name) = helper_target(node, kinds) {
                                    method.calls.push(name);
                                }
                            }
                        }
                        if method.is_test && fixed_delay(node, src, kinds) {
                            add(
                                &mut findings,
                                node,
                                "RUG1003",
                                format!(
                                    "test '{}' waits on a fixed delay; await a condition",
                                    identifier(method.name, src)
                                ),
                            );
                        }
                    }
                }
            }
        }
        if kind != kinds.comment && first_named_child(&mut cursor) {
            continue;
        }
        loop {
            let node = cursor.node();
            let kind = analysis_kind(node, kinds, file_namespace);
            if node.is_named() {
                if kind == kinds.if_statement
                    && node.child_by_field_id(kinds.alternative.get()).is_none()
                {
                    depth -= 1;
                } else if kind == kinds.lambda
                    || kind == kinds.anonymous
                    || kind == kinds.local_function
                {
                    let Some(Scope::Reset(previous)) = scopes.pop() else {
                        unreachable!("function scope")
                    };
                    depth = previous;
                } else if kind == kinds.method {
                    if trailing_else_if == Some(node) {
                        depth -= 1;
                    } else if matches!(scopes.last(), Some(Scope::Method(method)) if method.node == node)
                    {
                        let Some(Scope::Method(method)) = scopes.pop() else {
                            unreachable!()
                        };
                        let report =
                            method.is_test && !method.expected_exception && !method.assertion;
                        if let Some(scope) = types.last_mut().filter(|scope| {
                            method.node.parent().and_then(|parent| parent.parent())
                                == Some(scope.node)
                        }) {
                            if method.assertion {
                                scope.assertions.insert(identifier(method.name, src));
                            } else if report {
                                scope.tests.push(method);
                            }
                        } else if report {
                            report_assertion(&mut findings, &method, src, kinds, show_suppressed);
                        }
                    }
                } else if kinds.types.contains(&kind) {
                    let scope = types.pop().expect("type scope");
                    for method in scope.tests {
                        if !method
                            .calls
                            .iter()
                            .any(|name| scope.assertions.contains(&identifier(*name, src)))
                        {
                            report_assertion(&mut findings, &method, src, kinds, show_suppressed);
                        }
                    }
                }
            }
            if next_named_sibling(&mut cursor) {
                break;
            }
            if !cursor.goto_parent() {
                return findings;
            }
        }
    }
}

fn analysis_kind(node: Node, kinds: &Kinds, file_namespace: bool) -> u16 {
    let kind = node.kind_id();
    if kind == kinds.local_function
        && file_namespace
        && node
            .parent()
            .is_some_and(|parent| parent.kind_id() == kinds.global_statement)
    {
        // Roslyn keeps these as namespace members even though C# does not allow them.
        kinds.method
    } else {
        kind
    }
}

fn using_after_unterminated_extern_alias(node: Node) -> bool {
    // Roslyn parses an unterminated extern alias as a statement and skips the following usings.
    std::iter::successors(node.parent(), Node::parent)
        .find(|ancestor| ancestor.kind() == "using_directive")
        .is_some_and(|directive| {
            std::iter::successors(directive.prev_named_sibling(), Node::prev_named_sibling)
                .take_while(|sibling| {
                    matches!(
                        sibling.kind(),
                        "extern_alias_directive" | "using_directive" | "comment"
                    )
                })
                .any(|sibling| {
                    sibling.kind() == "extern_alias_directive"
                        && sibling
                            .child(sibling.child_count().saturating_sub(1) as u32)
                            .is_some_and(|token| token.kind() == ";" && token.is_missing())
                })
        })
}

fn inside_skipped_member(node: Node, src: &[u8]) -> bool {
    let is_else = |member: Node| {
        member.kind() == "method_declaration"
            && member
                .child_by_field_name("returns")
                .is_some_and(|keyword| &src[keyword.byte_range()] == b"else")
    };
    std::iter::successors(node.parent(), Node::parent)
        .take_while(|parent| !matches!(parent.kind(), "method_declaration" | "local_function_statement"
            | "lambda_expression" | "anonymous_method_expression"))
        .any(|parent| parent.kind() == "constructor_declaration"
            && parent.child_by_field_name("name").is_some_and(|name| &src[name.byte_range()] == b"if")
            && parent.next_named_sibling().is_some_and(is_else)
            // An orphaned else can follow the brace that prematurely closed the actual method.
            && parent.prev_named_sibling().filter(|member| is_else(*member)).is_some_and(|orphan|
                orphan.prev_named_sibling().filter(|method| method.kind() == "method_declaration")
                    .and_then(|method| method.child_by_field_name("body"))
                    .is_some_and(|body| body.kind() == "block" && body.end_position().row == orphan.start_position().row)))
}

fn report_assertion(
    findings: &mut Vec<PendingFinding>,
    method: &Method<'_>,
    src: &[u8],
    kinds: &Kinds,
    show_suppressed: bool,
) {
    let reason = suppression_reason(method.node, src, kinds);
    if reason.is_none() || show_suppressed {
        findings.push(PendingFinding {
            byte_offset: method.name.start_byte(),
            rule: "RUG1001",
            message: format!("test '{}' has no assertion", identifier(method.name, src)),
            suppression: reason.map(|reason| reason.trim().to_owned()),
        });
    }
}

fn suppression_reason<'a>(
    node: Node,
    src: &'a [u8],
    kinds: &Kinds,
) -> Option<std::borrow::Cow<'a, str>> {
    let member = node
        .parent()
        .filter(|parent| parent.kind_id() == kinds.global_statement)
        .unwrap_or(node);
    let comment = member
        .prev_named_sibling()
        .filter(|node| node.kind_id() == kinds.comment)?;
    let prefix = b"// rug-ignore RUG1001:";
    let text = &src[comment.byte_range()];
    if !text.starts_with(prefix) {
        return None;
    }
    let mut start = comment.start_byte();
    let mut end = comment.end_byte();
    // Tree-sitter line comments can include the carriage return in CRLF.
    if text.ends_with(b"\r") {
        end -= 1;
    }
    let gap = &src[end..node.start_byte()];
    let reason_start = comment.start_byte() + prefix.len();
    let reason = String::from_utf8_lossy(&src[reason_start..end]);
    if (reason_start..end).any(|offset| newline_len(src, offset) != 0) || reason.trim().is_empty() {
        return None;
    }
    while start > 0 && matches!(src[start - 1], b' ' | b'\t') {
        start -= 1;
    }
    let standalone = start == 0
        || (start.saturating_sub(3)..start)
            .any(|offset| newline_len(src, offset) == start - offset);
    let newline = if gap.is_empty() {
        0
    } else {
        newline_len(gap, 0)
    };
    (standalone
        && newline != 0
        && gap[newline..]
            .iter()
            .all(|byte| matches!(byte, b' ' | b'\t')))
    .then_some(reason)
}

fn configured_assertion(node: Node, src: &[u8], kinds: &Kinds, config: &Config) -> bool {
    if config.assertions.is_empty() {
        return false;
    }
    let Some(target) = node.child_by_field_id(kinds.function.get()) else {
        return false;
    };
    let name = if target.kind_id() == kinds.member {
        target
            .child_by_field_id(kinds.name.get())
            .and_then(|name| last_identifier(name, kinds))
    } else {
        last_identifier(target, kinds)
    };
    let Some(name) = name else { return false };
    if config.assertions.contains(identifier(name, src).as_ref()) {
        return true;
    }
    target.kind_id() == kinds.member
        && qualified_call(target, src, kinds).is_some_and(|name| config.assertions.contains(&name))
}

fn qualified_call(node: Node, src: &[u8], kinds: &Kinds) -> Option<String> {
    let mut parts = Vec::new();
    let mut receiver = node;
    while receiver.kind_id() == kinds.member {
        let name = receiver.child_by_field_id(kinds.name.get())?;
        if !parts.is_empty() && name.kind_id() != kinds.identifier {
            return None;
        }
        parts.push(identifier(last_identifier(name, kinds)?, src));
        receiver = receiver.child_by_field_id(kinds.expression.get())?;
    }
    if receiver.kind_id() != kinds.identifier && receiver.kind_id() != kinds.this_keyword {
        return None;
    }
    parts.push(identifier(receiver, src));
    parts.reverse();
    Some(parts.join("."))
}

fn first_named_child(cursor: &mut TreeCursor) -> bool {
    if !cursor.goto_first_child() {
        return false;
    }
    loop {
        if cursor.node().is_named() {
            return true;
        }
        if !cursor.goto_next_sibling() {
            cursor.goto_parent();
            return false;
        }
    }
}

fn next_named_sibling(cursor: &mut TreeCursor) -> bool {
    while cursor.goto_next_sibling() {
        if cursor.node().is_named() {
            return true;
        }
    }
    false
}

fn helper_target<'tree>(node: Node<'tree>, kinds: &Kinds) -> Option<Node<'tree>> {
    let mut target = node.child_by_field_id(kinds.function.get())?;
    if target.kind_id() == kinds.member {
        if target.child_by_field_id(kinds.expression.get())?.kind_id() != kinds.this_keyword {
            return None;
        }
        target = target.child_by_field_id(kinds.name.get())?;
    }
    if target.kind_id() == kinds.identifier || target.kind_id() == kinds.generic {
        last_identifier(target, kinds)
    } else {
        None
    }
}

fn fixed_delay(node: Node, src: &[u8], kinds: &Kinds) -> bool {
    let Some((receiver, name)) = member_target(node, src, kinds) else {
        return false;
    };
    if receiver == "Thread" && name == "Sleep" {
        return true;
    }
    if receiver != "Task" || name != "Delay" {
        return false;
    }
    let Some(argument) = single_argument(node, kinds) else {
        return false;
    };
    if numeric(argument, kinds) {
        return true;
    }
    let Some((receiver, name)) = member_target(argument, src, kinds) else {
        return false;
    };
    receiver == "TimeSpan"
        && name.starts_with("From")
        && single_argument(argument, kinds).is_some_and(|argument| numeric(argument, kinds))
}

fn member_target<'a>(
    node: Node,
    src: &'a [u8],
    kinds: &Kinds,
) -> Option<(Cow<'a, str>, Cow<'a, str>)> {
    if node.kind_id() != kinds.invocation {
        return None;
    }
    let target = node.child_by_field_id(kinds.function.get())?;
    if target.kind_id() != kinds.member {
        return None;
    }
    let name = target.child_by_field_id(kinds.name.get())?;
    if name.kind_id() != kinds.identifier {
        return None;
    }
    let receiver = target.child_by_field_id(kinds.expression.get())?;
    let receiver = if receiver.kind_id() == kinds.identifier {
        receiver
    } else if receiver.kind_id() == kinds.qualified || receiver.kind_id() == kinds.member {
        receiver.child_by_field_id(kinds.name.get())?
    } else {
        return None;
    };
    if receiver.kind_id() != kinds.identifier {
        return None;
    }
    Some((identifier(receiver, src), identifier(name, src)))
}

fn single_argument<'tree>(node: Node<'tree>, kinds: &Kinds) -> Option<Node<'tree>> {
    let arguments = node.child_by_field_id(kinds.arguments.get())?;
    let mut result = None;
    let mut count = 0;
    for i in 0..arguments.named_child_count() {
        let child = arguments.named_child(i as u32)?;
        if child.kind_id() != kinds.argument {
            continue;
        }
        count += 1;
        let name = child.child_by_field_id(kinds.name.get());
        for j in 0..child.named_child_count() {
            let expression = child.named_child(j as u32)?;
            if Some(expression) != name && expression.kind_id() != kinds.comment {
                result = Some(expression);
            }
        }
    }
    if count == 1 {
        result
    } else {
        None
    }
}

fn numeric(node: Node, kinds: &Kinds) -> bool {
    node.kind_id() == kinds.integer || node.kind_id() == kinds.real
}

fn last_identifier<'tree>(mut node: Node<'tree>, kinds: &Kinds) -> Option<Node<'tree>> {
    loop {
        let kind = node.kind_id();
        if kind == kinds.identifier {
            return Some(node);
        }
        if kind == kinds.qualified || kind == kinds.alias {
            node = node.child_by_field_id(kinds.name.get())?;
        } else if kind == kinds.generic {
            node = (0..node.named_child_count())
                .filter_map(|i| node.named_child(i as u32))
                .find(|child| child.kind_id() == kinds.identifier)?;
        } else {
            return None;
        }
    }
}
