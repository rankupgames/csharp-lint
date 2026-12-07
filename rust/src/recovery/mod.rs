use std::borrow::Cow;
use tree_sitter::{InputEdit, Node, Parser, Tree};

mod completion;
mod rewrite;

use completion::{complete_at_eof, complete_lexical_tail, complete_tail, remaining_delimiters};
pub(crate) use rewrite::is_unexpanded_class;
use rewrite::{rewrite_errors, template_scopes_supported};

#[derive(Clone, Copy)]
struct RecoveryInput<'a> {
    tree: &'a Tree,
    source: &'a [u8],
    original: &'a [u8],
}

#[derive(Clone, Copy)]
enum Completion {
    DelimiterOnly,
    FinishBuffer,
    EmptyType,
}

struct InteriorRepairs<'a> {
    input: RecoveryInput<'a>,
    tried: Vec<(&'static [u8], usize, &'static str)>,
}

impl InteriorRepairs<'_> {
    fn insert(
        &mut self,
        parser: &mut Parser,
        delimiter: &'static [u8],
        candidates: Vec<(usize, &'static str)>,
        completion: Completion,
        accepts: impl Fn(Node, &str) -> bool,
    ) -> Option<(Tree, Vec<u8>)> {
        // Both candidate trees propose repairs to the same underlying input.
        // Each delimiter has one validator in the interior recovery strategies.
        let candidates = candidates.into_iter().filter(|&(offset, following)| {
            let attempt = (delimiter, offset, following);
            if self.tried.contains(&attempt) {
                return false;
            }
            self.tried.push(attempt);
            true
        });
        insert_delimiter(
            parser, self.input, delimiter, candidates, completion, accepts,
        )
    }
}

fn nodes(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    walk_nodes(root, |_| true)
}

fn walk_nodes<'tree>(
    root: Node<'tree>,
    descend: impl Fn(Node<'tree>) -> bool,
) -> impl Iterator<Item = Node<'tree>> {
    let mut cursor = root.walk();
    let mut next = Some(root);
    std::iter::from_fn(move || {
        let node = next?;
        if !descend(node) || !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    next = None;
                    return Some(node);
                }
            }
        }
        next = Some(cursor.node());
        Some(node)
    })
}

pub fn repair(
    parser: &mut Parser,
    tree: &Tree,
    source: &[u8],
    original: &[u8],
) -> Result<(Tree, Vec<u8>), Option<Tree>> {
    let input = RecoveryInput {
        tree,
        source,
        original,
    };
    let mut interior = InteriorRepairs {
        input,
        tried: Vec::new(),
    };
    let rewritten = rewrite_errors(tree, source, original)
        .and_then(|bytes| settle(parser, bytes, Some(original), Some((tree, source))))
        .filter(|(tree, _)| template_scopes_supported(tree.root_node(), source));
    let candidates = rewritten
        .as_ref()
        .map(|(tree, bytes)| (tree, bytes.as_slice()));
    let mut member_scope_anchors = None;
    for (candidate, bytes) in candidates
        .into_iter()
        .chain(std::iter::once((tree, source)))
    {
        let root = candidate.root_node();
        if !root.has_error() {
            return Ok((candidate.clone(), Vec::new()));
        }
        let anchors = member_scope_anchors.get_or_insert_with(|| member_scope_offsets(source));
        if let Some(recovery) = close_member_scope(parser, candidate, anchors, &mut interior) {
            return Ok(recovery);
        }
        if has_only_missing_delimiters(root, bytes) {
            return Ok((candidate.clone(), Vec::new()));
        }
        if let Some(completed) = complete_at_eof(parser, candidate, bytes) {
            return Ok(completed);
        }
        if let Some(completed) = complete_lexical_tail(parser, candidate, bytes) {
            return Ok(completed);
        }
        // Use the source for insertion. Rewrites alone can change how an omission is parsed.
        if let Some(recovery) = close_interior_list(parser, candidate, &mut interior)
            .or_else(|| restore_separator(parser, candidate, &mut interior))
        {
            return Ok(recovery);
        }
    }
    recover_conditional_type(parser, tree, source, original)
        .map(|tree| (tree, Vec::new()))
        .ok_or_else(|| rewritten.map(|(tree, _)| tree))
}

fn recover_conditional_type(
    parser: &mut Parser,
    tree: &Tree,
    source: &[u8],
    original: &[u8],
) -> Option<Tree> {
    // Only preprocessing can leave the inactive #error header in otherwise blank bytes.
    if std::ptr::eq(source, original) {
        return None;
    }
    let root = tree.root_node();
    let mut cursor = root.walk();
    let block = root
        .named_children(&mut cursor)
        .filter(|node| node.kind() == "global_statement")
        .filter_map(|statement| statement.named_child(0))
        .find(|child| child.kind() == "block")?;
    let brace = block.start_byte();
    let gap = source[..brace].trim_ascii_end().len();
    let inactive_header = &original[gap..brace];
    let start = gap
        + inactive_header
            .windows(b"#error ".len())
            .rposition(|word| word == b"#error ")?;
    let after_error = original[start..brace]
        .iter()
        .position(|&byte| matches!(byte, b'\n' | b'\r'))?;
    if original[start + after_error..brace].trim_ascii() != b"#endif" {
        return None;
    }

    let mut rewritten = source.to_vec();
    rewritten[start..start + b"class _".len()].copy_from_slice(b"class _");
    let recovered = parser.parse(&rewritten, None)?;
    let root = recovered.root_node();
    if root.has_error() {
        return None;
    }
    let wrapper = root.descendant_for_byte_range(start, start + 5)?.parent()?;
    let body = wrapper.child_by_field_name("body")?;
    if wrapper.kind() != "class_declaration" || body.start_byte() != brace {
        return None;
    }
    let mut cursor = body.walk();
    // Roslyn recovers nested classes at compilation-unit scope. No lint rule needs the shell
    // if its other members are fields or simple expression-bodied methods.
    let safe = body
        .named_children(&mut cursor)
        .all(|member| match member.kind() {
            "class_declaration" | "comment" => true,
            "field_declaration" | "method_declaration" => {
                let bytes = &original[member.byte_range()];
                (member.kind() == "field_declaration"
                    || member
                        .child_by_field_name("body")
                        .is_some_and(|body| body.kind() == "arrow_expression_clause"))
                    && !super::may_have_test_or_if(bytes)
                    && !super::style::has_list_between_directives(bytes)
            }
            _ => false,
        });
    drop(cursor);
    safe.then_some(recovered)
}

fn close_interior_list(
    parser: &mut Parser,
    tree: &Tree,
    repairs: &mut InteriorRepairs<'_>,
) -> Option<(Tree, Vec<u8>)> {
    let source = repairs.input.source;
    let mut openings = Vec::new();
    let mut balanced = true;
    let mut previous = "";
    let mut likely = Vec::new();
    let mut candidates = Vec::new();
    for node in nodes(tree.root_node()) {
        if !node.is_missing() {
            // Error recovery can lex the reserved keyword as an identifier.
            let kind = match node.kind() {
                "identifier" if &source[node.byte_range()] == b"if" => "if",
                kind => kind,
            };
            match kind {
                "(" => openings.push(previous),
                ")" => balanced &= openings.pop().is_some(),
                ";" | "{" | "}" | "if"
                    if !openings.is_empty()
                        && candidates.len() < 8
                        && node.parent().is_some_and(|parent| {
                            parent.has_error()
                                || parent.parent().is_some_and(|outer| outer.has_error())
                        }) =>
                {
                    let following = match kind {
                        ";" => ";",
                        "{" => "{",
                        "}" => "}",
                        _ => "if",
                    };
                    candidates.push((node.start_byte(), following));
                }
                "identifier"
                    if !openings.is_empty()
                        && candidates.len() < 8
                        && source[node.end_byte()..]
                            .trim_ascii_start()
                            .starts_with(b"(")
                        && source[..node.start_byte()]
                            .last()
                            .is_some_and(u8::is_ascii_whitespace)
                        && source[..node.start_byte()]
                            .trim_ascii_end()
                            .last()
                            .is_some_and(|&byte| {
                                super::word_char(byte) || matches!(byte, b')' | b']')
                            }) =>
                {
                    candidates.push((node.start_byte(), "identifier"));
                }
                _ => {}
            }
            if likely.len() < 8
                && (kind == "{"
                    && openings.last().is_some_and(|header| {
                        matches!(
                            *header,
                            "if" | "switch"
                                | "while"
                                | "for"
                                | "foreach"
                                | "using"
                                | "lock"
                                | "fixed"
                                | "catch"
                        )
                    })
                    || kind == ";" && previous == "("
                    || kind == "=>"
                        && previous == "identifier"
                        && node.parent().is_some_and(|error| error.is_error()))
            {
                let following = match kind {
                    "{" => "{",
                    ";" => ";",
                    _ => "=>",
                };
                likely.push((node.start_byte(), following));
            }
            if node.child_count() == 0 && kind != "comment" {
                previous = kind;
            }
        }
    }
    if balanced && openings.len() == 1 {
        likely.retain(|point| !candidates.contains(point));
        candidates.extend(likely);
    } else {
        candidates = likely;
    }
    repairs.insert(
        parser,
        b")",
        candidates,
        Completion::FinishBuffer,
        |parent, following| match parent.kind() {
            "argument_list" => matches!(following, ";" | "}"),
            "parameter_list" => {
                following == "{"
                    || following == "=>"
                        && parent
                            .parent()
                            .is_some_and(|owner| owner.kind() == "lambda_expression")
            }
            "lambda_expression" if following == "=>" => {
                let mut children = parent.walk();
                let has_parameter = parent
                    .named_children(&mut children)
                    .any(|child| child.kind() == "implicit_parameter");
                has_parameter
            }
            "if_statement" => {
                matches!(following, "{" | "if" | ";")
                    || (following == "identifier"
                        && parent
                            .child_by_field_name("consequence")
                            .is_some_and(|body| {
                                body.kind() == "expression_statement"
                                    && body.named_child(0).is_some_and(|expression| {
                                        expression.kind() == "invocation_expression"
                                    })
                            }))
            }
            "switch_statement" | "while_statement" | "for_statement" | "foreach_statement"
            | "using_statement" | "lock_statement" | "fixed_statement" | "catch_declaration" => {
                following == "{"
            }
            _ => false,
        },
    )
}

fn restore_separator(
    parser: &mut Parser,
    tree: &Tree,
    repairs: &mut InteriorRepairs<'_>,
) -> Option<(Tree, Vec<u8>)> {
    let source = repairs.input.source;
    let mut errors = Vec::new();
    let mut previous: Option<Node> = None;
    let mut candidates = Vec::new();
    let mut line_breaks = Vec::new();
    let mut attributes = Vec::new();
    let mut bare_identifiers = Vec::new();
    for node in nodes(tree.root_node()) {
        if node.is_error() {
            errors.push(node.byte_range());
            if attributes.len() < 8
                && node
                    .parent()
                    .is_some_and(|list| list.kind() == "attribute_list")
                && node
                    .prev_named_sibling()
                    .is_some_and(|attribute| attribute.kind() == "attribute")
                && source[node.byte_range()]
                    .strip_prefix(b"@")
                    .is_some_and(|name| {
                        !name.is_empty() && name.iter().copied().all(super::word_char)
                    })
            {
                attributes.push((node.start_byte(), ""));
            }
            if bare_identifiers.len() < 8
                && node.parent().is_some_and(|block| block.kind() == "block")
                && node.named_child(0).is_some_and(|name| {
                    name.kind() == "identifier" && name.byte_range() == node.byte_range()
                })
                && source[node.end_byte()..]
                    .trim_ascii_start()
                    .starts_with(b"}")
            {
                bare_identifiers.push((node.end_byte(), ""));
            }
        }
        if node.child_count() == 0 && !node.is_missing() && node.kind() != "comment" {
            let before_else = &source[node.byte_range()] == b"else";
            if let Some(last) = previous
                .replace(node)
                .filter(|last| {
                    before_else
                        || errors.iter().any(|error| {
                            error.start <= node.start_byte()
                                && last.end_byte() <= error.end
                                && (last.start_byte() >= error.start
                                    || node.start_byte() < error.end)
                        })
                })
                .filter(|last| {
                    (last.end_position().row < node.start_position().row
                        && (last.is_named() || matches!(last.kind(), ")" | "]" | "}")))
                        || (node.kind() == "}" && last.kind() == ")")
                        || (node.is_error()
                            && node
                                .parent()
                                .is_some_and(|owner| owner.kind() == "member_access_expression")
                            && matches!(last.kind(), ")" | "\""))
                        || (before_else
                            && last.kind() == ")"
                            && last
                                .parent()
                                .and_then(|arguments| arguments.parent())
                                .and_then(|call| call.parent())
                                .is_some_and(|statement| {
                                    statement.kind() == "expression_statement"
                                        && statement.has_error()
                                }))
                })
            {
                let offset = last.end_byte();
                let following = if before_else { "else" } else { "" };
                let before_if = &source[node.byte_range()] == b"if" && last.kind() == "]";
                if before_else
                    || before_if
                    || (node.kind() == "}"
                        && last.kind() == ")"
                        && node.parent().is_some_and(|parent| {
                            parent.kind() == "block"
                                || parent.parent().is_some_and(|owner| {
                                    owner.is_error()
                                        || parent.kind() == "initializer_expression"
                                            && owner.kind() == "invocation_expression"
                                            && owner.has_error()
                                })
                        }))
                    || last.end_position().row == node.start_position().row
                    || last.parent().is_some_and(|owner| owner.is_error())
                {
                    candidates.push((offset, following));
                    if candidates.len() == 8 {
                        break;
                    }
                } else if line_breaks.len() < 8 {
                    line_breaks.push((offset, following));
                }
            }
        }
    }
    candidates.extend(line_breaks.into_iter().take(8 - candidates.len()));
    repairs
        .insert(
            parser,
            b",",
            attributes,
            Completion::DelimiterOnly,
            |list, _| list.kind() == "attribute_list",
        )
        .or_else(|| {
            repairs.insert(
                parser,
                b";",
                candidates,
                Completion::DelimiterOnly,
                |statement, following| {
                    can_recover_terminator(statement)
                        || (following == "else"
                            && statement.kind() == "expression_statement"
                            && statement.parent().is_some_and(|branch| {
                                branch.kind() == "if_statement"
                                    && branch.child_by_field_name("consequence") == Some(statement)
                                    && branch.child_by_field_name("alternative").is_some()
                            }))
                },
            )
        })
        // Keep the original identifier without synthesizing a helper call.
        .or_else(|| {
            repairs.insert(
                parser,
                b"++;",
                bare_identifiers,
                Completion::FinishBuffer,
                |statement, _| {
                    statement.kind() == "expression_statement"
                        && statement.named_child(0).is_some_and(|expression| {
                            expression.kind() == "postfix_unary_expression"
                                && expression
                                    .named_child(0)
                                    .is_some_and(|operand| operand.kind() == "identifier")
                        })
                },
            )
        })
}

fn can_recover_terminator(node: Node) -> bool {
    match node.kind() {
        "using_directive" => true,
        "expression_statement"
        | "return_statement"
        | "throw_statement"
        | "local_declaration_statement" => {
            node.parent().is_some_and(|block| block.kind() == "block")
        }
        "field_declaration" => {
            let mut cursor = node.walk();
            let Some(declaration) = node
                .named_children(&mut cursor)
                .find(|child| child.kind() == "variable_declaration")
            else {
                return false;
            };
            let Some(variable) =
                declaration.named_child(declaration.named_child_count().saturating_sub(1) as u32)
            else {
                return false;
            };
            variable.named_child(1).is_some_and(|value| {
                matches!(
                    value.kind(),
                    "lambda_expression" | "anonymous_method_expression"
                ) && value
                    .child_by_field_name("body")
                    .is_some_and(|body| body.kind() == "block")
            })
        }
        _ => false,
    }
}

fn member_scope_offsets(source: &[u8]) -> Vec<usize> {
    source
        .iter()
        .enumerate()
        .filter_map(|(offset, byte)| {
            let tail = &source[offset..];
            let anchor = match byte {
                b'p' => {
                    tail.starts_with(b"public")
                        || tail.starts_with(b"private")
                        || tail.starts_with(b"protected")
                }
                b'i' => tail.starts_with(b"internal"),
                b'c' => tail.starts_with(b"case"),
                b'r' => tail.starts_with(b"return"),
                _ => false,
            };
            anchor.then_some(offset)
        })
        .collect()
}

fn close_member_scope(
    parser: &mut Parser,
    tree: &Tree,
    anchors: &[usize],
    repairs: &mut InteriorRepairs<'_>,
) -> Option<(Tree, Vec<u8>)> {
    let source = repairs.input.source;
    let mut candidates = Vec::new();
    let mut missing_body = Vec::new();
    let mut empty_types = Vec::new();
    for node in walk_nodes(tree.root_node(), |node| {
        if node.child_count() == 0 {
            return false;
        }
        if node.has_error() {
            return true;
        }
        // Clean descendants can only hide a bare access modifier or a missing switch or lambda body.
        // A body keyword can sit immediately after the subtree, separated only by whitespace.
        let start = node.start_byte();
        let end = node.end_byte();
        let next = anchors.partition_point(|&offset| offset < start);
        anchors.get(next).is_some_and(|&offset| {
            offset < end || source[end..offset].iter().all(u8::is_ascii_whitespace)
        })
    }) {
        let nested_type = node.kind() == "local_declaration_statement"
            && node.has_error()
            && node
                .next_named_sibling()
                .is_some_and(|block| block.kind() == "block")
            && node
                .named_child(0)
                .and_then(|declaration| declaration.child_by_field_name("type"))
                .is_some_and(|keyword| {
                    matches!(
                        &source[keyword.byte_range()],
                        b"class" | b"struct" | b"interface" | b"enum"
                    )
                });
        let bare_member =
            node.kind() == "local_function_statement" && starts_with_access_modifier(node, source);
        if (nested_type || bare_member)
            && node
                .parent()
                .and_then(|block| block.parent())
                .is_some_and(|method| method.kind() == "method_declaration")
        {
            candidates.push((node.start_byte(), ""));
        }
        if node.kind() == "accessor_declaration"
            && node.parent().is_some_and(|list| {
                list.is_error() || list.kind() == "accessor_list" && list.has_error()
            })
            && node
                .child_by_field_name("body")
                .is_some_and(|body| body.kind() == "block")
            && node.next_named_sibling().is_some_and(|next| {
                next.kind() != "accessor_declaration"
                    || next.has_error()
                        && next
                            .child_by_field_name("name")
                            .is_some_and(|name| name.kind() == "identifier")
            })
        {
            candidates.push((node.end_byte(), "accessor_list"));
        }
        if node.kind() == "accessor_declaration"
            && node.has_error()
            && missing_body.len() < 8
            && node
                .child_by_field_name("name")
                .is_some_and(|name| name.kind() != "identifier")
        {
            let mut children = node.walk();
            let condition = node.named_children(&mut children).find(|child| {
                child.is_error()
                    && source[child.byte_range()]
                        .strip_prefix(b"if")
                        .is_some_and(|rest| rest.trim_ascii_start().starts_with(b"("))
            });
            if let Some(condition) = condition {
                missing_body.push((condition.start_byte(), ""));
            }
        }
        if missing_body.len() < 8 && matches!(node.kind(), ")" | "=>") {
            let rest = source[node.end_byte()..].trim_ascii_start();
            let next = source.len() - rest.len();
            if node.kind() == ")"
                && rest
                    .strip_prefix(b"case")
                    .is_some_and(|tail| tail.first().is_some_and(u8::is_ascii_whitespace))
                && node.parent().is_some_and(|owner| owner.is_error())
            {
                missing_body.push((next, "switch_body"));
            } else if node.kind() == "=>"
                && rest
                    .strip_prefix(b"return")
                    .is_some_and(|tail| tail.first().is_some_and(u8::is_ascii_whitespace))
            {
                missing_body.push((next, "lambda"));
            }
        }
        if empty_types.len() < 8 && node.kind() == "class_declaration" && node.has_error() {
            if let Some(name) = node.child_by_field_name("name") {
                let mut children = node.walk();
                if node.named_children(&mut children).any(|child| {
                    child.is_error()
                        && child.start_position().row > name.end_position().row
                        && child
                            .next_named_sibling()
                            .is_some_and(|parameters| parameters.kind() == "parameter_list")
                }) {
                    empty_types.push((name.end_byte(), ""));
                }
            }
        }
        if candidates.len() >= 8 {
            break;
        }
    }
    // A type keyword or bare access modifier starts a member. Earlier functions can stay local.
    repairs
        .insert(
            parser,
            b"}",
            candidates,
            Completion::DelimiterOnly,
            |block, following| {
                if following == "accessor_list" {
                    return block.kind() == following;
                }
                block.kind() == "block"
                    && block
                        .parent()
                        .filter(|method| method.kind() == "method_declaration")
                        .and_then(|method| method.next_named_sibling())
                        .is_some_and(|member| {
                            matches!(
                                member.kind(),
                                "class_declaration"
                                    | "struct_declaration"
                                    | "interface_declaration"
                                    | "enum_declaration"
                            ) || member.kind() == "method_declaration"
                        })
            },
        )
        .or_else(|| {
            repairs.insert(
                parser,
                b"{",
                missing_body,
                Completion::DelimiterOnly,
                |block, following| {
                    if following == "switch_body" {
                        return block.kind() == following;
                    }
                    if following == "lambda" {
                        return block.kind() == "block"
                            && block
                                .parent()
                                .is_some_and(|lambda| lambda.kind() == "lambda_expression")
                            && block.named_child_count() == 1
                            && block
                                .named_child(0)
                                .is_some_and(|statement| statement.kind() == "return_statement")
                            && !super::may_have_test_if_or_list(
                                &source[block.start_byte()..block.end_byte() - 1],
                            );
                    }
                    block.kind() == "block"
                        && block
                            .parent()
                            .is_some_and(|accessor| accessor.kind() == "accessor_declaration")
                        && block
                            .named_child(0)
                            .is_some_and(|statement| statement.kind() == "if_statement")
                },
            )
        })
        .or_else(|| {
            repairs.insert(
                parser,
                b"{}",
                empty_types,
                Completion::EmptyType,
                |body, _| body.kind() == "declaration_list" && body.named_child_count() == 0,
            )
        })
}

fn starts_with_access_modifier(node: Node, source: &[u8]) -> bool {
    node.named_child(0).is_some_and(|child| {
        child.kind() == "modifier"
            && matches!(
                &source[child.byte_range()],
                b"public" | b"private" | b"protected" | b"internal"
            )
    })
}

fn insert_delimiter(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    delimiter: &[u8],
    candidates: impl IntoIterator<Item = (usize, &'static str)>,
    completion: Completion,
    accepts: impl Fn(Node, &str) -> bool,
) -> Option<(Tree, Vec<u8>)> {
    for (offset, following) in candidates {
        let end = offset + delimiter.len();
        let insert = |text: &[u8]| [&text[..offset], delimiter, &text[offset..]].concat();
        let original = insert(input.original);
        let Some((mut candidate, mut bytes)) = settle(
            parser,
            insert(input.source),
            Some(&original),
            Some((input.tree, input.source)),
        ) else {
            continue;
        };
        if matches!(completion, Completion::EmptyType) && candidate.root_node().has_error() {
            let extra_brace = {
                let root = candidate.root_node();
                let mut children = root.walk();
                let token = root
                    .named_children(&mut children)
                    .filter(|child| child.is_error())
                    .filter_map(|error| error.child(0))
                    .find(|token| token.kind() == "}");
                token.map(|brace| brace.start_byte())
            };
            if let Some(brace) = extra_brace {
                let mut adjusted = bytes.clone();
                adjusted[brace] = b' ';
                let Some(reparsed) = settle(
                    parser,
                    adjusted,
                    Some(&original),
                    Some((&candidate, &bytes)),
                ) else {
                    continue;
                };
                (candidate, bytes) = reparsed;
            }
        }
        let mut suffix = Vec::new();
        let root = candidate.root_node();
        if root.has_error() {
            if !has_only_missing_delimiters(root, &bytes) {
                if !matches!(completion, Completion::FinishBuffer) {
                    continue;
                }
                // An editor buffer can be missing both a list delimiter and its final block braces.
                let Some((closers, None)) = remaining_delimiters(&candidate, &bytes) else {
                    continue;
                };
                let ending = RecoveryInput {
                    tree: &candidate,
                    source: &bytes,
                    original: &bytes,
                };
                let Some(completed) = complete_tail(parser, ending, &closers) else {
                    continue;
                };
                (candidate, suffix) = completed;
            }
        } else if union_return_methods(root, &bytes).next().is_some() {
            continue;
        }
        let root = candidate.root_node();
        let Some(token) = root
            .descendant_for_byte_range(end - 1, end)
            .filter(|token| {
                token.end_byte() == end
                    && (token.kind().as_bytes() == &delimiter[delimiter.len() - 1..]
                        || following == "interpolation" && token.kind() == "interpolation_brace")
            })
        else {
            continue;
        };
        if !token.parent().is_some_and(|parent| {
            accepts(parent, following)
                && (suffix.is_empty()
                    || delimiter != b")"
                    || matches!(parent.kind(), "argument_list" | "parameter_list"))
        }) {
            continue;
        }
        let Some(first) = root
            .descendant_for_byte_range(offset, offset + 1)
            .filter(|token| {
                token.start_byte() == offset
                    && (delimiter.starts_with(token.kind().as_bytes())
                        || following == "interpolation" && token.kind() == "interpolation_brace")
            })
        else {
            continue;
        };
        let completed = if suffix.is_empty() {
            Cow::Borrowed(bytes.as_slice())
        } else {
            Cow::Owned([bytes.as_slice(), &suffix].concat())
        };
        if !template_scopes_supported(root, &original) || has_misplaced_member(root, &completed) {
            continue;
        }
        // The recovered node shape survives the edit. Diagnostics use the original byte offsets.
        candidate.edit(&InputEdit {
            start_byte: offset,
            old_end_byte: end,
            new_end_byte: offset,
            start_position: first.start_position(),
            old_end_position: token.end_position(),
            new_end_position: first.start_position(),
        });
        return Some((candidate, suffix));
    }
    None
}

// Parses and rewrites until stable. A rewrite can expose tokens that an enclosing error hid.
// Rewrites keep byte offsets.
fn settle(
    parser: &mut Parser,
    bytes: Vec<u8>,
    original: Option<&[u8]>,
    previous: Option<(&Tree, &[u8])>,
) -> Option<(Tree, Vec<u8>)> {
    let mut tree = parse_after_edit(parser, &bytes, previous)?;
    let original = original.unwrap_or(&bytes);
    let mut rewritten: Option<Vec<u8>> = None;
    for _ in 0..4 {
        if !tree.root_node().has_error() {
            break;
        }
        let current = rewritten.as_deref().unwrap_or(&bytes);
        let Some(next) = rewrite_errors(&tree, current, original).filter(|next| next != current)
        else {
            break;
        };
        tree = parse_after_edit(parser, &next, Some((&tree, current)))?;
        rewritten = Some(next);
    }
    Some((tree, rewritten.unwrap_or(bytes)))
}

fn parse_after_edit(
    parser: &mut Parser,
    source: &[u8],
    previous: Option<(&Tree, &[u8])>,
) -> Option<Tree> {
    let edited = previous.map(|(tree, old)| {
        let mut tree = tree.clone();
        if let Some(edit) = super::source_edit(old, source) {
            tree.edit(&edit);
        }
        tree
    });
    parser.parse(source, edited.as_ref())
}

pub fn has_invalid_lambda_initializer(node: Node, source: &[u8]) -> bool {
    node.kind() == "parenthesized_expression"
        && node.has_error()
        && node
            .parent()
            .is_some_and(|owner| owner.kind() == "variable_declarator")
        && source[node.byte_range()]
            .strip_prefix(b"(")
            .is_some_and(|tail| tail.trim_ascii_start().starts_with(b"=>"))
}

pub fn block_closed_by_pattern_error<'tree>(
    error: Node<'tree>,
    source: &[u8],
) -> Option<Node<'tree>> {
    if !error.is_error() {
        return None;
    }
    let text = &source[error.byte_range()];
    if !text.ends_with(b"}") || text.contains(&b'{') {
        return None;
    }
    let parent = error.parent()?;
    let branch = match parent.kind() {
        "is_pattern_expression" => parent
            .parent()
            .filter(|node| node.kind() == "if_statement")?,
        "if_statement"
            if parent
                .child_by_field_name("condition")
                .is_some_and(|condition| {
                    condition.end_byte() <= error.start_byte()
                        && nodes(condition).any(|node| node.kind() == "is_pattern_expression")
                }) =>
        {
            parent
        }
        _ => return None,
    };
    branch.parent().filter(|block| block.kind() == "block")
}

fn has_only_missing_delimiters(root: Node, source: &[u8]) -> bool {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if node.is_missing() {
            match (node.kind(), node.parent()) {
                ("}", Some(block)) if block.kind() == "block" => {}
                (")", Some(list))
                    if matches!(
                        list.kind(),
                        "argument_list" | "parameter_list" | "attribute_argument_list"
                    ) => {}
                ("!", Some(expression))
                    if expression.kind() == "postfix_unary_expression"
                        && expression
                            .named_child(0)
                            .is_some_and(|value| value.kind() == "checked_expression") => {}
                // A missing terminator in an embedded statement can change which if owns an else.
                (";", Some(statement)) if can_recover_terminator(statement) => {}
                _ => return false,
            }
            continue;
        }
        if node.is_error() {
            return false;
        }
        let before = pending.len();
        let mut cursor = node.walk();
        pending.extend(
            node.children(&mut cursor)
                .filter(|child| child.has_error() || child.is_missing()),
        );
        if pending.len() == before {
            return false;
        }
    }
    // Roslyn can read a legacy return type as a union keyword on malformed input.
    union_return_methods(root, source).next().is_none()
}

pub fn has_ambiguous_union(root: Node, source: &[u8]) -> bool {
    // The primary grammar can read a named union case list as untyped method parameters.
    union_return_methods(root, source).any(|method| {
        let Some(list) = method.child_by_field_name("parameters") else {
            return false;
        };
        let mut cursor = list.walk();
        let mut parameters = list
            .named_children(&mut cursor)
            .filter(|node| node.kind() != "comment");
        let named_case = |node: Node| {
            node.kind() == "parameter"
                && node.named_child_count() == 1
                && node
                    .child_by_field_name("name")
                    .is_some_and(|name| !name.is_missing())
        };
        parameters.next().is_some_and(named_case) && parameters.all(named_case)
    })
}

pub fn trailing_else_if<'tree>(root: Node<'tree>, source: &[u8]) -> Option<Node<'tree>> {
    if !root.has_error() {
        return None;
    }
    let last_index = u32::try_from(root.named_child_count().checked_sub(1)?).ok()?;
    let error = root.named_child(last_index)?;
    if !error.is_error() || source[error.byte_range()].trim_ascii() != b"}" {
        return None;
    }
    let body = error.prev_named_sibling()?.child_by_field_name("body")?;
    let last_index = u32::try_from(body.named_child_count().checked_sub(1)?).ok()?;
    let branch = body.named_child(last_index)?;
    let call = branch.prev_named_sibling()?;
    let condition = call.prev_named_sibling()?;
    let previous_else = condition.prev_named_sibling()?;
    let previous_if = previous_else.prev_named_sibling()?;
    let field_is = |node: Node, field, text: &[u8]| {
        node.child_by_field_name(field)
            .is_some_and(|value| &source[value.byte_range()] == text)
    };
    // After an opening brace is lost, a trailing if/else-if can parse as three members.
    // The final block still belongs to the else-if, so its contents start one level deep.
    (branch.kind() == "method_declaration"
        && field_is(branch, "returns", b"else")
        && field_is(branch, "name", b"if")
        && call.kind() == "constructor_declaration"
        && call.child_by_field_name("body").is_none()
        && condition.kind() == "constructor_declaration"
        && condition.has_error()
        && field_is(condition, "name", b"if")
        && previous_else.kind() == "method_declaration"
        && field_is(previous_else, "returns", b"else")
        && previous_if.kind() == "method_declaration"
        && field_is(previous_if, "returns", b"if")
        && field_is(previous_if, "name", b"if"))
    .then_some(branch)
}

fn has_misplaced_member(root: Node, source: &[u8]) -> bool {
    // A missing interior brace can make a member parse as a local function.
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        if node.kind() == "local_function_statement"
            && node.parent().is_some_and(|parent| parent.kind() == "block")
            && node
                .named_child(0)
                .is_none_or(|first| first.kind() != "attribute_list")
            && node.named_children(&mut cursor).any(|child| {
                child.kind() == "modifier"
                    && matches!(
                        &source[child.byte_range()],
                        b"public" | b"private" | b"protected" | b"internal"
                    )
            })
        {
            return true;
        }
        pending.extend(node.named_children(&mut cursor));
    }
    false
}

fn union_return_methods<'a>(
    root: Node<'a>,
    source: &'a [u8],
) -> impl Iterator<Item = Node<'a>> + 'a {
    std::str::from_utf8(source)
        .into_iter()
        .flat_map(|text| text.match_indices("union"))
        .filter_map(move |(start, keyword)| {
            let end = start + keyword.len();
            let token = root
                .descendant_for_byte_range(start, end)
                .filter(|node| node.byte_range() == (start..end) && node.kind() == "identifier")?;
            token.parent().filter(|node| {
                matches!(
                    node.kind(),
                    "method_declaration" | "local_function_statement"
                ) && node
                    .child_by_field_name("returns")
                    .or_else(|| node.child_by_field_name("type"))
                    == Some(token)
            })
        })
}
