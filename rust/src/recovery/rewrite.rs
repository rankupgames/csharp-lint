use std::borrow::Cow;
use tree_sitter::{Node, Tree};

use super::walk_nodes;

const TEMPLATE_CLASS: &[u8] = b"$saferootidentifiername$";

pub(super) fn rewrite_errors(tree: &Tree, source: &[u8], original: &[u8]) -> Option<Vec<u8>> {
    let mut rewritten = Cow::Borrowed(source);
    let has_tests = std::cell::OnceCell::new();
    let has_tests = || *has_tests.get_or_init(|| crate::may_have_tests(source));
    if original.contains(&b'#')
        && original
            .windows(b"#line (".len())
            .any(|window| window == b"#line (")
        && !has_tests()
    {
        rewrite_mapped_markup(&mut rewritten, source, original);
    }
    let clean_rewrites = clean_rewrite_offsets(source);
    for node in walk_nodes(tree.root_node(), |node| {
        if node.has_error() {
            return true;
        }
        let index = clean_rewrites.partition_point(|&offset| offset < node.start_byte());
        clean_rewrites
            .get(index)
            .is_some_and(|&offset| offset < node.end_byte())
    }) {
        let kind = node.kind();
        if let Some(replacement) = contextual_identifier(kind, node, source) {
            rewritten.to_mut()[node.byte_range()].copy_from_slice(replacement);
            continue;
        }
        if kind == "ERROR" {
            if let Some((first, last)) = template_delimiters(node, source) {
                rewritten.to_mut()[first] = b'_';
                rewritten.to_mut()[last] = b'_';
            } else if let Some((offset, replacement)) =
                missing_expression_or_terminator(node, source, original)
            {
                rewritten.to_mut()[offset..offset + replacement.len()].copy_from_slice(replacement);
            } else if let Some((end, replacement)) = invalid_assignment_value(node, source) {
                let value = &mut rewritten.to_mut()[node.start_byte()..end];
                for byte in value.iter_mut().filter(|byte| !byte.is_ascii_whitespace()) {
                    *byte = b' ';
                }
                value[0] = replacement;
            } else if stray_markup_statement(node, source) && !has_tests() {
                let statement = &mut rewritten.to_mut()[node.byte_range()];
                statement.fill(b' ');
                statement[0] = b';';
            } else if matches!(
                &source[node.byte_range()],
                b"\xc2\x85" | b"\xe2\x80\xa8" | b"\xe2\x80\xa9"
            ) {
                let newline = &mut rewritten.to_mut()[node.byte_range()];
                newline.fill(b' ');
                *newline.last_mut().unwrap() = b'\n';
            }
            continue;
        }
        if let Some((offset, replacement)) = missing_function_expression(kind, node, source) {
            rewritten.to_mut()[offset..offset + replacement.len()].copy_from_slice(replacement);
        } else if kind == "#if"
            && node.parent().is_some_and(|parent| parent.is_error())
            && std::iter::successors(node.parent(), Node::parent)
                .any(|parent| parent.kind() == "interpolation")
        {
            rewritten.to_mut()[node.start_byte()] = b' ';
        } else if let Some(end) = conditional_before_markup(kind, node, source) {
            let statement = &mut rewritten.to_mut()[node.end_byte()..end];
            statement.fill(b' ');
            statement[..4].copy_from_slice(b"(1);");
        }
    }
    match rewritten {
        Cow::Borrowed(_) => None,
        Cow::Owned(bytes) => Some(bytes),
    }
}

// Inside a subtree without errors, only contextual async and a missing function
// body before `if` can trigger a rewrite. Index their possible token positions.
fn clean_rewrite_offsets(source: &[u8]) -> Vec<usize> {
    let mut offsets = Vec::new();
    for (start, &byte) in source.iter().enumerate() {
        if byte == b'a'
            && source[start..]
                .strip_prefix(b"async")
                .is_some_and(|rest| matches!(rest.trim_ascii_start().first(), Some(b')' | b':')))
        {
            offsets.push(start);
        } else if byte == b'i'
            && source[start..]
                .strip_prefix(b"if")
                .is_some_and(|rest| rest.trim_ascii_start().starts_with(b"("))
        {
            let before = source[..start].trim_ascii_end();
            if matches!(before.last(), Some(b'>' | b')')) {
                offsets.push(before.len() - 1);
            }
        }
    }
    offsets
}

fn rewrite_mapped_markup(rewritten: &mut Cow<'_, [u8]>, source: &[u8], original: &[u8]) {
    let mut offset = 0;
    let mut mapped_line = false;
    for raw in original.split_inclusive(|&byte| byte == b'\n') {
        let line = raw.trim_ascii();
        let start = offset + raw.len() - raw.trim_ascii_start().len();
        offset += raw.len();
        if line.is_empty() {
            continue;
        }
        if mapped_line
            && source.get(start..start + line.len()) == Some(line)
            && is_mapped_markup(line)
        {
            let statement = &mut rewritten.to_mut()[start..start + line.len()];
            let semicolon = statement.last() == Some(&b';');
            statement.fill(b' ');
            if semicolon {
                *statement.last_mut().unwrap() = b';';
            } else {
                statement[0] = b';';
            }
        }
        mapped_line = line.starts_with(b"#line (")
            && (line.ends_with(b".razor\"") || line.ends_with(b".cshtml\""));
    }
}

fn is_mapped_markup(line: &[u8]) -> bool {
    if crate::may_have_if(line) {
        return false;
    }
    let text = line.strip_suffix(b";").unwrap_or(line).trim_ascii_end();
    let Some(close) = text.windows(2).rposition(|pair| pair == b"</") else {
        return false;
    };
    let Some(tag) = text[close + 2..]
        .strip_suffix(b">")
        .filter(|tag| !tag.is_empty() && tag.iter().all(u8::is_ascii_alphabetic))
    else {
        return false;
    };
    let before = text[..close].trim_ascii_end();
    if let Some(open) = before.iter().position(|&byte| byte == b'<') {
        let name = before[..open].trim_ascii_end();
        return name
            .strip_prefix(b"@")
            .is_some_and(|name| !name.is_empty() && name.iter().copied().all(crate::word_char))
            && before[open + 1..]
                .strip_prefix(tag)
                .and_then(|text| text.strip_prefix(b">"))
                .is_some_and(|literal| {
                    literal.iter().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'!' | b'.')
                    })
                });
    }
    let mut words = before
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty());
    words.clone().nth(1).is_some()
        && words.all(|word| {
            word.iter().all(u8::is_ascii_alphabetic)
                && !matches!(
                    word,
                    b"if"
                        | b"else"
                        | b"return"
                        | b"throw"
                        | b"yield"
                        | b"break"
                        | b"continue"
                        | b"case"
                )
        })
}

fn contextual_identifier(kind: &str, node: Node, source: &[u8]) -> Option<&'static [u8]> {
    if !matches!(kind, "async" | "await" | "identifier" | "ERROR") {
        return None;
    }
    let mut rest = source[node.end_byte()..]
        .iter()
        .copied()
        .skip_while(u8::is_ascii_whitespace);
    let text = &source[node.byte_range()];
    match (kind, text) {
        ("async" | "identifier" | "ERROR", b"async")
            if matches!(rest.next(), Some(b')' | b':')) =>
        {
            Some(b"_sync")
        }
        ("await", b"await")
            if node.parent().is_some_and(|parent| {
                parent.kind() == "await_expression" && parent.has_error()
            }) && rest.next() == Some(b'.') =>
        {
            Some(b"_wait")
        }
        // A `with` expression continues with `{`, so `with` before a member access or a logical operator is a name.
        ("ERROR", b"with")
            if matches!(
                (rest.next(), rest.next()),
                (Some(b'.'), _) | (Some(b'&'), Some(b'&')) | (Some(b'|'), Some(b'|'))
            ) =>
        {
            Some(b"_ith")
        }
        _ => None,
    }
}

fn missing_function_expression(
    kind: &str,
    node: Node,
    source: &[u8],
) -> Option<(usize, &'static [u8])> {
    let replacement: &[u8] = match kind {
        "=>" => b"default;",
        ")" if node
            .parent()
            .filter(|parameters| parameters.kind() == "parameter_list")
            .and_then(|parameters| parameters.prev_sibling())
            .is_some_and(|keyword| keyword.kind() == "delegate") =>
        {
            b"{};"
        }
        _ => return None,
    };
    let rest = source[node.end_byte()..].trim_ascii_start();
    if !rest
        .strip_prefix(b"if")
        .is_some_and(|tail| tail.trim_ascii_start().starts_with(b"("))
    {
        return None;
    }
    let next = source.len() - rest.len();
    let start = next.checked_sub(replacement.len())?;
    // Complete only the initializer, leaving the next statement in its enclosing scope.
    (start >= node.end_byte() && source[start..next].iter().all(|&byte| byte == b' '))
        .then_some((start, replacement))
}

fn template_delimiters(node: Node, source: &[u8]) -> Option<(usize, usize)> {
    let start = node.start_byte();
    if source.get(start) != Some(&b'$') {
        return None;
    }
    let parent = node.parent()?;
    let namespace = matches!(
        parent.kind(),
        "namespace_declaration" | "file_scoped_namespace_declaration"
    ) && parent
        .child_by_field_name("body")
        .is_none_or(|body| start < body.start_byte());
    const PARAMETERS: [&[u8]; 3] = [
        b"$safeprojectname$",
        b"$saferootprojectname$",
        TEMPLATE_CLASS,
    ];
    for parameter in PARAMETERS {
        let bounds = if source[start..].starts_with(parameter) {
            Some((start, start + parameter.len() - 1))
        } else if source[..=start].ends_with(parameter) {
            Some((start + 1 - parameter.len(), start))
        } else {
            None
        };
        if let Some((first, last)) = bounds {
            let prefix = source[..first].trim_ascii_end();
            let keyword = prefix
                .strip_suffix(b"namespace")
                .is_some_and(|before| before.last().is_none_or(|&byte| !crate::word_char(byte)));
            if namespace || keyword || !crate::may_have_tests(source) {
                return Some((first, last));
            }
            let template_header = parameter == TEMPLATE_CLASS
                && parent.kind() == "class_declaration"
                && parent
                    .child_by_field_name("body")
                    .is_some_and(|body| start < body.start_byte());
            let using_alias = std::iter::successors(Some(parent), Node::parent)
                .any(|owner| owner.kind() == "using_directive");
            if (template_header || using_alias)
                && !crate::may_have_if(source)
                && !crate::style::has_list_between_directives(source)
            {
                return Some((first, last));
            }
        }
    }
    None
}

pub(crate) fn is_unexpanded_class(node: Node, source: &[u8]) -> bool {
    node.kind() == "class_declaration"
        && node
            .child_by_field_name("name")
            .is_some_and(|name| source[name.byte_range()].starts_with(TEMPLATE_CLASS))
}

pub(super) fn template_scopes_supported(root: Node, source: &[u8]) -> bool {
    if !source.contains(&b'$') || !crate::may_have_tests(source) {
        return true;
    }
    // A placeholder-led class can change how Roslyn interprets its enclosing type.
    source
        .windows(TEMPLATE_CLASS.len())
        .enumerate()
        .filter(|(_, word)| *word == TEMPLATE_CLASS)
        .all(|(start, _)| {
            let class = root
                .descendant_for_byte_range(start, start + TEMPLATE_CLASS.len())
                .filter(|name| name.kind() == "identifier" && name.start_byte() == start)
                .and_then(|name| name.parent())
                .filter(|&owner| is_unexpanded_class(owner, source));
            class.is_none_or(|class| {
                class.parent().is_some_and(|parent| {
                    parent.kind() == "compilation_unit"
                        || parent
                            .parent()
                            .is_some_and(|namespace| namespace.kind() == "namespace_declaration")
                })
            })
        })
}

fn missing_expression_or_terminator(
    node: Node,
    source: &[u8],
    original: &[u8],
) -> Option<(usize, &'static [u8])> {
    let parent = node.parent()?;
    let start = node.start_byte();
    let end = node.end_byte();
    let before = source[..start].trim_ascii_end();
    let gap = &source[before.len()..start];
    if &source[start..end] == b"@"
        && source[end..].starts_with(b"(")
        && matches!(parent.kind(), "assignment_expression" | "binary_expression")
    {
        return Some((start, b" "));
    }
    if parent.kind() == "block"
        && source[end..].starts_with(b";")
        && source[..start].ends_with(b"    ")
        && bare_shift(&source[start..end])
    {
        return Some((start - 4, b"_ = "));
    }
    if parent.kind() == "block"
        && parent
            .parent()
            .is_some_and(|owner| owner.kind() == "accessor_declaration")
        && source[end..].trim_ascii_start().starts_with(b"{")
    {
        let replacement: &[u8] = match &source[start..end] {
            b"get" | b"set" | b"add" => b";  ",
            b"init" => b";   ",
            b"remove" => b";     ",
            _ => b"",
        };
        if !replacement.is_empty() {
            return Some((start, replacement));
        }
    }
    if parent.kind() == "assignment_expression"
        && &source[start..end] == b";"
        && before.ends_with(b"=")
    {
        return gap
            .iter()
            .position(|&byte| byte == b' ')
            .map(|index| (before.len() + index, b"0".as_slice()));
    }
    if matches!(
        parent.kind(),
        "invocation_expression" | "member_access_expression"
    ) && matches!(before.last(), Some(b')' | b'"'))
        && gap.contains(&b'\n')
        && start < end
        && source[start..end].iter().copied().all(crate::word_char)
        && source[end..].trim_ascii_start().starts_with(&[
            if parent.kind() == "invocation_expression" {
                b'('
            } else {
                b'.'
            },
        ])
    {
        return gap
            .iter()
            .position(|&byte| byte == b' ')
            .map(|index| (before.len() + index, b";".as_slice()));
    }
    let arrow = parent.parent()?;
    if parent.kind() != "lambda_expression"
        || arrow.kind() != "arrow_expression_clause"
        || arrow.parent()?.kind() != "property_declaration"
    {
        return None;
    }
    let start = parent.start_byte();
    let before = source[..start].trim_ascii_end();
    if !before.ends_with(b"=>")
        || !original[before.len()..start]
            .windows(6)
            .any(|text| text == b"#error")
    {
        return None;
    }
    // Keep the next member separate when the selected branch has no property value.
    source[before.len()..start]
        .windows(2)
        .position(|bytes| bytes == b"  ")
        .map(|index| (before.len() + index, b"0;".as_slice()))
}

fn invalid_assignment_value(node: Node, source: &[u8]) -> Option<(usize, u8)> {
    let start = node.start_byte();
    if !node
        .parent()
        .is_some_and(|parent| parent.kind() == "assignment_expression")
        || !source[..start].trim_ascii_end().ends_with(b"=")
    {
        return None;
    }
    let tail = &source[start..];
    if tail.starts_with(b"@") {
        let end = tail
            .iter()
            .position(|&byte| byte != b'@' && !byte.is_ascii_whitespace())?;
        return match tail[end] {
            b';' => Some((start + end, b'0')),
            b'(' => Some((start + end, b' ')),
            _ => None,
        };
    }
    for keyword in [b"int".as_slice(), b"checked", b"unchecked"] {
        if tail
            .strip_prefix(keyword)
            .is_some_and(|rest| rest.trim_ascii_start().starts_with(b";"))
        {
            return Some((start + keyword.len(), b'0'));
        }
    }
    None
}

fn stray_markup_statement(node: Node, source: &[u8]) -> bool {
    if !node.parent().is_some_and(|parent| parent.kind() == "block")
        || !source[node.end_byte()..]
            .trim_ascii_start()
            .starts_with(b"}")
    {
        return false;
    }
    let text = &source[node.byte_range()];
    let Some(separator) = text.windows(2).position(|pair| pair == b"</") else {
        return false;
    };
    let plain_word = |word: &[u8]| !word.is_empty() && word.iter().all(u8::is_ascii_alphabetic);
    // Preserve a statement boundary for guard-clause detection at the end of the block.
    plain_word(&text[..separator])
        && text[separator + 2..]
            .strip_suffix(b">")
            .is_some_and(plain_word)
        && node
            .descendant_for_byte_range(node.start_byte(), node.start_byte() + separator)
            .is_some_and(|head| head.kind() == "identifier")
}

fn conditional_before_markup(kind: &str, node: Node, source: &[u8]) -> Option<usize> {
    if kind != "if" || !node.parent().is_some_and(|parent| parent.is_error()) {
        return None;
    }
    let tag = source[node.end_byte()..].strip_prefix(b"</")?;
    let name = tag
        .iter()
        .take_while(|byte| byte.is_ascii_alphabetic())
        .count();
    if name == 0 || tag.get(name) != Some(&b'>') {
        return None;
    }
    let end = node.end_byte() + 3 + name;
    (source[end..].trim_ascii_start().starts_with(b"}")).then_some(end)
}

fn bare_shift(text: &[u8]) -> bool {
    let mut tokens = text
        .split(u8::is_ascii_whitespace)
        .filter(|part| !part.is_empty());
    matches!((tokens.next(), tokens.next(), tokens.next(), tokens.next()),
        (Some(name), Some(b"<<" | b">>"), Some(count), None)
            if name.iter().copied().all(crate::word_char) && count.iter().all(u8::is_ascii_digit))
}
