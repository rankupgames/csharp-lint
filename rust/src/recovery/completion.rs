use tree_sitter::{Node, Parser, Tree};

use crate::preprocessor::{lex, Token};

use super::{
    has_misplaced_member, has_only_missing_delimiters, insert_delimiter, nodes, settle,
    union_return_methods, Completion, RecoveryInput,
};

pub(super) fn complete_at_eof(
    parser: &mut Parser,
    tree: &Tree,
    source: &[u8],
) -> Option<(Tree, Vec<u8>)> {
    let (closers, mismatch) = remaining_delimiters(tree, source)?;
    let input = RecoveryInput {
        tree,
        source,
        original: source,
    };
    let Some(offset) = mismatch else {
        return complete_tail(parser, input, &closers);
    };
    let open_blocks = closers
        .iter()
        .rev()
        .take_while(|&&close| close == b'}')
        .count();
    if open_blocks > 2 || closers.get(closers.len().checked_sub(open_blocks + 1)?) != Some(&b')') {
        return None;
    }
    if open_blocks == 1 {
        if let Some(repair) = insert_delimiter(
            parser,
            input,
            b"}",
            vec![(offset, ")")],
            Completion::FinishBuffer,
            |clause, _| clause.kind() == "property_pattern_clause",
        ) {
            return Some(repair);
        }
    }
    // A parenthesis can end an argument while its lambda body is still open.
    insert_delimiter(
        parser,
        input,
        &b"}}"[..open_blocks],
        vec![(offset, ")")],
        Completion::FinishBuffer,
        |block, _| {
            block.kind() == "block"
                && block
                    .parent()
                    .filter(|owner| {
                        matches!(
                            owner.kind(),
                            "lambda_expression" | "anonymous_method_expression"
                        )
                    })
                    .and_then(|lambda| lambda.parent())
                    .is_some_and(|parent| {
                        matches!(
                            parent.kind(),
                            "argument" | "parenthesized_expression" | "cast_expression"
                        )
                    })
        },
    )
}

pub(super) fn complete_lexical_tail(
    parser: &mut Parser,
    tree: &Tree,
    source: &[u8],
) -> Option<(Tree, Vec<u8>)> {
    if !source.contains(&b'"') && !source.windows(2).any(|pair| pair == b"/*") {
        return None;
    }
    let tokens = eof_tokens(source);
    complete_runaway_string(parser, tree, source, &tokens)
        .or_else(|| finish_lexical_tail(parser, source, &tokens, (tree, source)))
}

fn complete_runaway_string(
    parser: &mut Parser,
    tree: &Tree,
    source: &[u8],
    tokens: &[Token],
) -> Option<(Tree, Vec<u8>)> {
    let Some(Token::String {
        start,
        dollars: 1,
        verbatim: true,
        ..
    }) = tokens.get(1)
    else {
        return None;
    };
    let token = tree
        .root_node()
        .descendant_for_byte_range(*start, *start + 1)?;
    if token.kind() != "interpolation_start" || token.start_byte() != *start {
        return None;
    }
    let offset = unclosed_verbatim_hole(source, *start)?;
    if has_interpolation_format(&source[offset..]) {
        let input = RecoveryInput {
            tree,
            source,
            original: source,
        };
        return insert_delimiter(
            parser,
            input,
            b"}",
            vec![(offset, "interpolation")],
            Completion::DelimiterOnly,
            |hole, _| hole.kind() == "interpolation",
        );
    }
    // The original verbatim string is still open at EOF. The parser can mistake
    // its remaining text for declarations inside the interpolation.
    let mut masked = source.to_vec();
    for byte in masked[offset..]
        .iter_mut()
        .filter(|byte| !matches!(byte, b'\r' | b'\n'))
    {
        *byte = b' ';
    }
    finish_lexical_tail(parser, &masked, &eof_tokens(&masked), (tree, source))
}

fn unclosed_verbatim_hole(source: &[u8], start: usize) -> Option<usize> {
    let mut offset = start + 3;
    while let Some(&byte) = source.get(offset) {
        match byte {
            b'"' | b'{' if source.get(offset + 1) == Some(&byte) => offset += 2,
            b'"' => return None,
            b'{' => {
                let expression = source[offset + 1..].trim_ascii_start();
                let name = expression
                    .iter()
                    .take_while(|&&byte| crate::word_char(byte))
                    .count();
                if name == 0 {
                    return None;
                }
                let end = source.len() - expression.len() + name;
                let tail = source[end..].trim_ascii_start();
                if tail.starts_with(b"}") {
                    offset = source.len() - tail.len() + 1;
                } else {
                    return (tail.starts_with(b"\"\"") || tail.starts_with(b"</")).then_some(end);
                }
            }
            _ => offset += 1,
        }
    }
    None
}

fn has_interpolation_format(mut text: &[u8]) -> bool {
    let mut format = false;
    while let Some((&byte, rest)) = text.split_first() {
        text = rest;
        match byte {
            b'"' if text.starts_with(b"\"") => text = &text[1..],
            b'"' => return format,
            b':' => format = true,
            b'(' | b')' | b'[' | b']' | b'{' | b'}' if !format => return false,
            _ => {}
        }
    }
    false
}

fn eof_tokens(source: &[u8]) -> Vec<Token> {
    let mut tokens = vec![Token::Code {
        close: 0,
        braces: 0,
        parens: 0,
    }];
    let mut start = 0;
    for end in 0..source.len() {
        let newline = crate::newline_len(source, end);
        if newline == 0 || end < start {
            continue;
        }
        lex(&source[start..end + newline], start, &mut tokens);
        start = end + newline;
    }
    lex(&source[start..], start, &mut tokens);
    tokens
}

fn finish_lexical_tail(
    parser: &mut Parser,
    source: &[u8],
    tokens: &[Token],
    previous: (&Tree, &[u8]),
) -> Option<(Tree, Vec<u8>)> {
    let mut suffix = Vec::new();
    let last = source.trim_ascii_end().last().copied();
    for token in tokens.iter().copied().skip(1).rev() {
        match token {
            Token::Comment => suffix.extend_from_slice(b"*/"),
            Token::String {
                quotes,
                verbatim,
                multiline,
                ..
            } => {
                if multiline {
                    suffix.push(b'\n');
                }
                if quotes == 1
                    && !verbatim
                    && suffix.is_empty()
                    && source
                        .iter()
                        .rev()
                        .take_while(|&&byte| byte == b'\\')
                        .count()
                        % 2
                        != 0
                {
                    suffix.push(b'\\');
                }
                suffix.resize(suffix.len() + quotes, b'"');
            }
            Token::Code {
                close,
                braces,
                parens,
            } => {
                if suffix.is_empty() && matches!(last, Some(b'{' | b'.' | b'(')) {
                    suffix.extend_from_slice(b"_missing");
                }
                suffix.resize(suffix.len() + parens, b')');
                suffix.resize(suffix.len() + close + braces, b'}');
            }
        }
    }
    if suffix.is_empty() {
        return None;
    }
    let completed = [source, &suffix].concat();
    let (tree, completed) = settle(parser, completed, None, Some(previous))?;
    if valid_completed_tree(tree.root_node(), &completed) {
        return Some((tree, suffix));
    }
    let (closers, None) = remaining_delimiters(&tree, &completed)? else {
        return None;
    };
    let (tree, tail) = complete_tail(
        parser,
        RecoveryInput {
            tree: &tree,
            source: &completed,
            original: &completed,
        },
        &closers,
    )?;
    suffix.extend(tail);
    Some((tree, suffix))
}

pub(super) fn remaining_delimiters(tree: &Tree, source: &[u8]) -> Option<(Vec<u8>, Option<usize>)> {
    let mut closers = Vec::new();
    let track = |closers: &mut Vec<u8>, byte: u8| match byte {
        b'{' => {
            closers.push(b'}');
            true
        }
        b'(' => {
            closers.push(b')');
            true
        }
        b'[' => {
            closers.push(b']');
            true
        }
        b'}' | b')' | b']' => closers.pop() == Some(byte),
        _ => true,
    };
    let mut visible_end = 0;
    for node in nodes(tree.root_node()) {
        if !node.is_missing() && node.child_count() == 0 {
            // A grammar can hide a delimiter token, so the bytes between visible tokens count too.
            let hidden = &source[visible_end.min(node.start_byte())..node.start_byte()];
            if !hidden.iter().all(|&byte| track(&mut closers, byte)) {
                return None;
            }
            visible_end = node.end_byte();
            if matches!(node.kind(), "{" | "(" | "[" | "}" | ")" | "]") {
                if node.kind() == ")" && closers.last() == Some(&b'}') {
                    return Some((closers, Some(node.start_byte())));
                }
                if !track(&mut closers, source[node.start_byte()]) {
                    return None;
                }
            }
        }
    }
    Some((closers, None))
}

pub(super) fn complete_tail(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    closers: &[u8],
) -> Option<(Tree, Vec<u8>)> {
    let source = input.source;
    let open_calls = closers
        .iter()
        .rev()
        .take_while(|&&close| close == b')')
        .count();
    let open_blocks = closers.len() - open_calls;
    let tail = source.trim_ascii_end();
    if !closers[..open_blocks].iter().all(|&close| close == b'}') {
        if let Some((containers, [b')', b']'])) =
            closers.split_at_checked(closers.len().saturating_sub(2))
        {
            if tail.ends_with(b")") && containers.iter().all(|&close| close == b'}') {
                if let Some(completed) =
                    complete_lambda_header(parser, input, b"] _missing) ", containers.len())
                {
                    return Some(completed);
                }
            }
        }
        let prefix = if tail.ends_with(b".") {
            b"_missing: default".as_slice()
        } else {
            b""
        };
        return complete_nested_expression(parser, input, closers, prefix).or_else(|| {
            if tail.ends_with(b")") {
                complete_nested_expression(parser, input, closers, b";")
            } else {
                None
            }
        });
    }
    let mut suffix = vec![b'\n'];
    if open_calls == 0 && open_blocks != 0 {
        suffix.resize(open_blocks + 1, b'}');
        if let Some(tree) = parse_with_suffix(parser, input, &suffix) {
            return Some((tree, suffix));
        }
        suffix.truncate(1);
    }
    if tail.ends_with(b".") {
        // Complete a member name without using it as an assertion or a helper call.
        suffix.extend_from_slice(b"_missing()");
    } else if open_calls == 0 && !matches!(tail.last(), Some(b')' | b'"')) {
        return None;
    }
    let offset = source.len() + suffix.len();
    suffix.resize(suffix.len() + open_calls, b')');
    suffix.push(b';');
    suffix.resize(suffix.len() + open_blocks, b'}');
    if let Some(recovered) = parse_with_suffix(parser, input, &suffix) {
        let root = recovered.root_node();
        if (offset..offset + open_calls).all(|index| closes_argument_list(root, index))
            && terminates_statement(root, offset + open_calls, open_calls == 0)
        {
            return Some((recovered, suffix));
        }
    }
    if open_calls != 0 || !tail.ends_with(b")") {
        return None;
    }
    complete_switch(parser, input, open_blocks)
        .or_else(|| complete_lambda_header(parser, input, b"", open_blocks))
        .or_else(|| complete_parenthesized_expression(parser, input, open_blocks))
}

fn complete_switch(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    open_blocks: usize,
) -> Option<(Tree, Vec<u8>)> {
    // Both accepted owners sit inside a switch statement. Rewrites cannot create its keyword.
    if !input
        .source
        .windows(b"switch".len())
        .any(|word| word == b"switch")
    {
        return None;
    }
    for (prefix, owner) in [
        (b"\n{}".as_slice(), "switch_body"),
        (b"\n:break;", "switch_section"),
    ] {
        let mut suffix = prefix.to_vec();
        suffix.resize(suffix.len() + open_blocks, b'}');
        let Some(tree) = parse_with_suffix(parser, input, &suffix) else {
            continue;
        };
        let offset = input.source.len() + 1;
        if tree
            .root_node()
            .descendant_for_byte_range(offset, offset + 1)
            .is_some_and(|token| {
                token.kind().as_bytes() == &prefix[1..2]
                    && token.parent().is_some_and(|parent| parent.kind() == owner)
            })
        {
            return Some((tree, suffix));
        }
    }
    None
}

fn complete_lambda_header(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    parameters: &[u8],
    open_blocks: usize,
) -> Option<(Tree, Vec<u8>)> {
    let mut suffix = [b"\n", parameters, b"=> default;"].concat();
    suffix.resize(suffix.len() + open_blocks, b'}');
    let tree = parse_with_suffix(parser, input, &suffix)?;
    let arrow = input.source.len() + 1 + parameters.len();
    tree.root_node()
        .descendant_for_byte_range(arrow, arrow + 2)
        .is_some_and(|token| {
            token.kind() == "=>"
                && token
                    .parent()
                    .is_some_and(|lambda| lambda.kind() == "lambda_expression")
        })
        .then_some((tree, suffix))
}

fn complete_parenthesized_expression(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    open_blocks: usize,
) -> Option<(Tree, Vec<u8>)> {
    let mut suffix = b"\n._missing();".to_vec();
    suffix.resize(suffix.len() + open_blocks, b'}');
    let tree = parse_with_suffix(parser, input, &suffix)?;
    let dot = input.source.len() + 1;
    tree.root_node()
        .descendant_for_byte_range(dot, dot + 1)
        .filter(|token| token.kind() == ".")
        .and_then(|token| token.parent())
        .is_some_and(|member| {
            member.kind() == "member_access_expression"
                && member
                    .child_by_field_name("expression")
                    .is_some_and(|receiver| receiver.kind() == "parenthesized_expression")
        })
        .then_some((tree, suffix))
}

fn parse_with_suffix(parser: &mut Parser, input: RecoveryInput<'_>, suffix: &[u8]) -> Option<Tree> {
    let completed = [input.source, suffix].concat();
    // The completion can expose contextual keywords that the cut hid, such as `await.` at the end.
    let (tree, completed) = settle(parser, completed, None, Some((input.tree, input.source)))?;
    valid_completed_tree(tree.root_node(), &completed).then_some(tree)
}

fn valid_completed_tree(root: Node, source: &[u8]) -> bool {
    let resolved = if root.has_error() {
        has_only_missing_delimiters(root, source)
    } else {
        union_return_methods(root, source).next().is_none()
    };
    resolved && !has_misplaced_member(root, source)
}

fn complete_nested_expression(
    parser: &mut Parser,
    input: RecoveryInput<'_>,
    closers: &[u8],
    prefix: &[u8],
) -> Option<(Tree, Vec<u8>)> {
    let source = input.source;
    if !matches!(closers.last(), Some(b'}' | b']')) {
        return None;
    }
    let mut suffix = [b"\n", prefix].concat();
    let first_closer = suffix.len();
    for (index, &close) in closers.iter().enumerate().rev() {
        suffix.push(close);
        if close == b')' && index > 0 && closers[index - 1] == b'}' {
            suffix.push(b';');
        }
    }
    let tree = parse_with_suffix(parser, input, &suffix)?;
    let root = tree.root_node();
    let mut closes_expression = false;
    if prefix == b";" && !terminates_statement(root, source.len() + 1, false) {
        return None;
    }
    for (index, &byte) in suffix.iter().enumerate().skip(first_closer) {
        let offset = source.len() + index;
        if byte == b';' {
            if !terminates_statement(root, offset, false) {
                return None;
            }
            continue;
        }
        let token = root
            .descendant_for_byte_range(offset, offset + 1)
            .filter(|node| node.kind().as_bytes() == [byte] && node.start_byte() == offset)?;
        let parent = token.parent()?;
        match (byte, parent.kind()) {
            (b'}', "block") => {
                closes_expression |= parent.parent().is_some_and(|owner| {
                    matches!(
                        owner.kind(),
                        "lambda_expression" | "anonymous_method_expression"
                    )
                })
            }
            (b'}', "property_pattern_clause" | "initializer_expression")
            | (b']', "collection_expression") => closes_expression = true,
            (b'}', "declaration_list")
            | (b')', "argument_list" | "parenthesized_expression" | "if_statement") => {}
            _ => return None,
        }
    }
    closes_expression.then_some((tree, suffix))
}

fn closes_argument_list(root: Node, offset: usize) -> bool {
    root.descendant_for_byte_range(offset, offset + 1)
        .is_some_and(|token| {
            token.kind() == ")"
                && token.start_byte() == offset
                && token.parent().is_some_and(|parent| {
                    matches!(parent.kind(), "argument_list" | "parenthesized_expression")
                        || control_body_field(parent).is_some()
                })
        })
}

fn control_body_field(node: Node) -> Option<&'static str> {
    match node.kind() {
        "if_statement" => Some("consequence"),
        "while_statement" | "for_statement" | "foreach_statement" | "using_statement"
        | "lock_statement" | "fixed_statement" => Some("body"),
        _ => None,
    }
}

fn terminates_statement(root: Node, offset: usize, has_closed_list: bool) -> bool {
    let Some(statement) = root
        .descendant_for_byte_range(offset, offset + 1)
        .filter(|node| node.kind() == ";")
        .and_then(|node| node.parent())
    else {
        return false;
    };
    let expression = match statement.kind() {
        "expression_statement" | "return_statement" | "throw_statement" | "yield_statement" => {
            statement.named_child(0)
        }
        "local_declaration_statement" => return true,
        "method_declaration" | "local_function_statement" => {
            match statement.child_by_field_name("body") {
                None => return has_closed_list,
                Some(body) if body.kind() == "arrow_expression_clause" => body.named_child(0),
                _ => return false,
            }
        }
        // An empty body adds no call, so it can complete an open condition.
        "empty_statement" => {
            return statement.parent().is_some_and(|parent| {
                control_body_field(parent).and_then(|field| parent.child_by_field_name(field))
                    == Some(statement)
            })
        }
        _ => return false,
    };
    let mut expression = expression;
    while let Some(node) = expression {
        expression = match node.kind() {
            "await_expression" | "parenthesized_expression" => node.named_child(0),
            "assignment_expression" => node.child_by_field_name("right"),
            "invocation_expression"
            | "object_creation_expression"
            | "implicit_object_creation_expression" => return true,
            _ => return false,
        };
    }
    false
}
