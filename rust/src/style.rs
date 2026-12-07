use std::collections::HashSet;
use tree_sitter::Node;

use super::{identifier, newline_len};

pub fn has_list_break(src: &[u8]) -> bool {
    let may_be_space = |byte: u8| byte.is_ascii_whitespace() || byte == b'\x0b' || !byte.is_ascii();
    let mut offset = 0;
    while offset < src.len() {
        let newline = newline_len(src, offset);
        if newline == 0 {
            offset += 1;
            continue;
        }
        if matches!(
            src[..offset]
                .iter()
                .rev()
                .find(|&&byte| !may_be_space(byte)),
            Some(b'(' | b',')
        ) {
            return true;
        }
        offset += newline;
        while offset < src.len() && may_be_space(src[offset]) {
            offset += 1;
        }
        if matches!(src.get(offset), Some(b')' | b',')) {
            return true;
        }
    }
    false
}

pub fn has_list_between_directives(src: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(src) else {
        return true;
    };
    let mut previous = None;
    let mut open = false;
    for line in text
        .split(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'])
        .map(str::trim)
    {
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            open = false;
            previous = None;
            continue;
        }
        // Every wrap must be at a delimiter because each list item occupies one line.
        if !matches!(previous, Some(b'(' | b',')) && !line.starts_with([')', ',']) {
            open = false;
        }
        let mut line = line.as_bytes();
        let name = line
            .iter()
            .take_while(|&&byte| super::word_char(byte))
            .count();
        if name != 0 {
            let tail = line[name..].trim_ascii_start();
            if let Some(rest) = tail
                .strip_prefix(b":")
                .and_then(|rest| rest.trim_ascii_start().strip_prefix(b"="))
            {
                // A named argument in this form cannot be part of a diagnostic-free C# list.
                open = false;
                line = rest;
            }
        }
        if open && line.contains(&b')') {
            return true;
        }
        open |= line.contains(&b'(');
        previous = line.last().copied();
    }
    false
}

pub fn can_use_guard_clause(statement: Node, src: &[u8]) -> bool {
    if statement.child_by_field_name("alternative").is_some()
        || statement
            .child_by_field_name("condition")
            .is_none_or(|node| node.is_missing())
    {
        return false;
    }
    let Some(body) = statement
        .child_by_field_name("consequence")
        .filter(|node| node.kind() == "block")
    else {
        return false;
    };
    let mut cursor = body.walk();
    let mut statements = body
        .named_children(&mut cursor)
        .filter(|node| node.kind() != "comment");
    let Some(first) = statements.next() else {
        return false;
    };
    if simple_return(first, src) && statements.next().is_none() {
        return false;
    }

    let Some(block) = statement.parent().filter(|node| node.kind() == "block") else {
        return false;
    };
    let Some(owner) = block.parent() else {
        return false;
    };
    if owner.has_error()
        && (owner
            .child_by_field_name("name")
            .is_some_and(|name| starts_control_statement(&src[name.byte_range()]))
            || block.prev_named_sibling().is_some_and(|header| {
                header.is_error() && starts_control_statement(&src[header.byte_range()])
            }))
    {
        return false;
    }
    if block.has_error()
        && visit(
            block,
            |node| node.has_error(),
            |node| super::recovery::block_closed_by_pattern_error(node, src).is_some(),
        )
    {
        return false;
    }
    let last_index = u32::try_from(block.named_child_count() - 1).expect("tree-sitter child count");
    let mut trailing =
        std::iter::successors(block.named_child(last_index), Node::prev_named_sibling)
            .filter(|node| !matches!(node.kind(), "comment" | "local_function_statement"));
    let Some(last) = trailing.next() else {
        return false;
    };
    let has_return = simple_return(last, src);
    if (if has_return {
        trailing.next()
    } else {
        Some(last)
    }) != Some(statement)
    {
        return false;
    }

    let can_exit = match owner.kind() {
        "constructor_declaration" | "destructor_declaration" => !has_return || bare_return(last),
        "accessor_declaration"
            if owner
                .child_by_field_name("name")
                .is_some_and(|name| name.kind() != "get") =>
        {
            !has_return || bare_return(last)
        }
        "accessor_declaration" | "operator_declaration" | "conversion_operator_declaration" => {
            has_return
        }
        "method_declaration" | "local_function_statement" => {
            has_return || can_exit_without_value(owner, block, src)
        }
        "lambda_expression" | "anonymous_method_expression" => {
            owner
                .parent()
                .is_none_or(|parent| !super::recovery::has_invalid_lambda_initializer(parent, src))
                && (has_return || has_action_type(owner, src))
        }
        "block" => match recovered_accessor(block, owner, src) {
            Some(b"get") => has_return,
            Some(_) => !has_return || bare_return(last),
            None => false,
        },
        _ => false,
    };
    if !can_exit {
        return false;
    }

    let mut names = HashSet::new();
    let mut overlap = false;
    visit(
        statement,
        |_| true,
        |node| {
            if let Some(name) = declared_name(node) {
                names.insert(identifier(name, src));
            }
            false
        },
    );
    if !names.is_empty() {
        let mut cursor = block.walk();
        overlap = block
            .named_children(&mut cursor)
            .filter(|&other| other != statement)
            .any(|other| {
                visit(
                    other,
                    |_| true,
                    |node| {
                        declared_name(node)
                            .is_some_and(|name| names.contains(&identifier(name, src)))
                    },
                )
            });
    }
    !overlap
}

fn starts_control_statement(source: &[u8]) -> bool {
    let end = source
        .iter()
        .take_while(|&&byte| super::word_char(byte))
        .count();
    matches!(
        &source[..end],
        b"if" | b"else" | b"while" | b"for" | b"foreach" | b"switch" | b"using" | b"lock"
    )
}

fn recovered_accessor<'src>(body: Node, owner: Node, src: &'src [u8]) -> Option<&'src [u8]> {
    let keyword = &src[body
        .prev_named_sibling()
        .filter(|node| node.is_error())?
        .byte_range()];
    if !matches!(keyword, b"get" | b"set" | b"init" | b"add" | b"remove") {
        return None;
    }
    let property = owner
        .parent()
        .filter(|node| node.kind() == "global_statement")?
        .prev_named_sibling()?
        .named_child(0)
        .filter(|node| node.kind() == "local_declaration_statement" && node.has_error())?;
    // The C# parser can keep property accessors even after the enclosing type has ended.
    let terminator = property.child(property.child_count().checked_sub(1)? as u32)?;
    (terminator.kind() == ";" && terminator.is_missing()).then_some(keyword)
}

fn simple_return(node: Node, src: &[u8]) -> bool {
    if !matches!(node.kind(), "return_statement" | "throw_statement") {
        return false;
    }
    return_value(node).is_none_or(|value| {
        node.kind() == "return_statement"
            && matches!(
                &src[value.byte_range()],
                b"true" | b"false" | b"null" | b"default"
            )
    })
}

fn bare_return(node: Node) -> bool {
    node.kind() == "return_statement" && return_value(node).is_none()
}

fn return_value(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    let value = node
        .children(&mut cursor)
        .find(|child| !matches!(child.kind(), "return" | "throw" | ";" | "comment"));
    value
}

fn can_exit_without_value(owner: Node, block: Node, src: &[u8]) -> bool {
    let Some(ty) = owner
        .child_by_field_name("returns")
        .or_else(|| owner.child_by_field_name("type"))
    else {
        return false;
    };
    let (name, generic) = type_name(ty, src);
    let mut cursor = owner.walk();
    name == b"void"
        || (name == b"Task"
            && !generic
            && owner
                .named_children(&mut cursor)
                .any(|node| node.kind() == "modifier" && &src[node.byte_range()] == b"async"))
        || (name == b"IEnumerable"
            && visit(
                block,
                |node| {
                    !matches!(
                        node.kind(),
                        "lambda_expression"
                            | "anonymous_method_expression"
                            | "local_function_statement"
                    )
                },
                |node| node.kind() == "yield_statement",
            ))
}

fn has_action_type(mut function: Node, src: &[u8]) -> bool {
    while let Some(parent) = function
        .parent()
        .filter(|parent| parent.kind() == "parenthesized_expression")
    {
        function = parent;
    }
    let Some(parent) = function.parent() else {
        return false;
    };
    let ty = match parent.kind() {
        "cast_expression" => parent.child_by_field_name("type"),
        "variable_declarator" => parent
            .parent()
            .and_then(|declaration| declaration.child_by_field_name("type")),
        _ => None,
    };
    ty.is_some_and(|ty| type_name(ty, src).0 == b"Action")
}

fn type_name<'src>(mut ty: Node, src: &'src [u8]) -> (&'src [u8], bool) {
    if matches!(ty.kind(), "qualified_name" | "alias_qualified_name") {
        if let Some(name) = ty.child_by_field_name("name") {
            ty = name;
        }
    }
    if ty.kind() == "generic_name" {
        return (
            ty.named_child(0)
                .map_or(b"", |name| &src[name.byte_range()]),
            true,
        );
    }
    (
        src[ty.byte_range()]
            .strip_prefix(b"@")
            .unwrap_or(&src[ty.byte_range()]),
        false,
    )
}

fn declared_name(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "variable_declarator"
        | "declaration_expression"
        | "declaration_pattern"
        | "var_pattern"
        | "recursive_pattern"
        | "list_pattern"
        | "catch_declaration"
        | "parameter"
        | "parameter_list" => node.child_by_field_name("name"),
        "implicit_parameter" => Some(node),
        "foreach_statement" => node
            .child_by_field_name("left")
            .filter(|name| name.kind() == "identifier"),
        "identifier"
            if node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "tuple_pattern" | "parenthesized_variable_designation"
                )
            }) =>
        {
            Some(node)
        }
        _ => None,
    }
}

fn visit(
    root: Node,
    descend: impl Fn(Node) -> bool,
    mut matches: impl FnMut(Node) -> bool,
) -> bool {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_named() && matches(node) {
            return true;
        }
        if descend(node) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

pub fn fits_on_one_line(list: Node, src: &[u8]) -> bool {
    let start = list.start_byte();
    let end = list.end_byte();
    if !has_newline(&src[start..end]) || list.has_error() {
        return false;
    }

    let first = (0..start)
        .rev()
        .find(|&offset| newline_len(src, offset) != 0)
        .map_or(0, |offset| offset + newline_len(src, offset));
    let last = (end..src.len())
        .find(|&offset| newline_len(src, offset) != 0)
        .unwrap_or(src.len());
    let mut width = columns(&src[first..start]) + columns(&src[end..last]) + 2;
    let mut cursor = list.walk();
    let mut position = start + 1;
    let mut item_start = None;
    let mut item_end = position;
    let mut count = 0;
    for part in list.children(&mut cursor) {
        match part.kind() {
            "(" | "comment" => continue,
            ")" if part.start_byte() == part.end_byte() => return false,
            "," | ")" => {
                if !whitespace(&src[item_end..part.start_byte()]) {
                    return false;
                }
                let Some(first) = item_start.take() else {
                    return false;
                };
                let item = &src[first..item_end];
                if has_newline(item) {
                    return false;
                }
                width += columns(item) + if count == 0 { 0 } else { 2 };
                if width > 120 {
                    return false;
                }
                count += 1;
                position = part.end_byte();
                item_end = position;
            }
            _ => {
                if item_start.is_none() && !whitespace(&src[position..part.start_byte()]) {
                    return false;
                }
                item_start.get_or_insert(part.start_byte());
                item_end = part.end_byte();
            }
        }
    }
    count > 0
        && (!src[start..end].contains(&b'$')
            || !visit(
                list,
                |_| true,
                |node| node.kind() == "interpolation_brace" && node.start_byte() == node.end_byte(),
            ))
}

fn whitespace(text: &[u8]) -> bool {
    text.iter()
        .all(|&byte| byte.is_ascii_whitespace() || byte == b'\x0b')
        || std::str::from_utf8(text).is_ok_and(|text| text.chars().all(char::is_whitespace))
}

fn has_newline(src: &[u8]) -> bool {
    (0..src.len()).any(|offset| newline_len(src, offset) != 0)
}

fn columns(text: &[u8]) -> usize {
    text.iter().filter(|&&byte| byte == b'\t').count() * 3
        + if text.is_ascii() {
            text.len()
        } else {
            String::from_utf8_lossy(text).encode_utf16().count()
        }
}
