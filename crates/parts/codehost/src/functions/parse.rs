use super::{Budget, Call, Definition};
use sha2::{Digest, Sha256};
use tree_sitter::{Node, Parser};

pub(super) struct Parsers {
    rust: Parser,
    js: Parser,
}

impl Parsers {
    pub fn new() -> Result<Self, String> {
        let mut rust = Parser::new();
        let mut js = Parser::new();
        rust.set_language(&tree_sitter_rust::LANGUAGE.into())
            .map_err(|e| e.to_string())?;
        js.set_language(&tree_sitter_javascript::LANGUAGE.into())
            .map_err(|e| e.to_string())?;
        Ok(Self { rust, js })
    }

    pub fn definitions(
        &mut self,
        path: &str,
        source: &[u8],
        budget: &mut Budget,
    ) -> Result<Box<[Definition]>, String> {
        let rust = path.ends_with(".rs");
        let parser = if rust { &mut self.rust } else { &mut self.js };
        let tree = parser
            .parse(source, None)
            .ok_or("could not parse a source file")?;
        let mut out = Vec::<Definition>::new();
        let mut scopes: Vec<(usize, &str)> = Vec::new();
        let mut owners = Vec::new();
        let mut cursor = tree.walk();
        let mut enter = true;
        loop {
            let node = cursor.node();
            if enter {
                if let Some(name) = container(node).and_then(|n| n.utf8_text(source).ok()) {
                    scopes.push((node.id(), name));
                }
                if let Some((name, body)) = definition(node)
                    && let Ok(leaf) = name.utf8_text(source)
                    && !leaf.is_empty()
                {
                    let separator = if rust { "::" } else { "." };
                    let size = scopes
                        .iter()
                        .map(|(_, s)| s.len() + separator.len())
                        .sum::<usize>()
                        + leaf.len();
                    budget.take(size_of::<Definition>() + size)?;
                    let mut full = String::with_capacity(size);
                    for (_, part) in &scopes {
                        full.push_str(part);
                        full.push_str(separator);
                    }
                    full.push_str(leaf);
                    let (first, last) = extent(node, source);
                    let span = first.start_byte()..last.end_byte();
                    let digest = Sha256::digest(&source[span.clone()]).into();
                    scopes.push((node.id(), leaf));
                    owners.push((node.id(), out.len(), body.byte_range()));
                    out.push(Definition {
                        name: full.into_boxed_str(),
                        start: first.start_position().row + 1,
                        end: last.end_position().row + 1,
                        span,
                        digest,
                        calls: Vec::new(),
                    });
                }
                if let Some((_, index, body)) = owners.last()
                    && body.contains(&node.start_byte())
                    && let Some(target) = callee(node)
                    && let Ok(name) = target.utf8_text(source)
                {
                    let calls = &mut out[*index].calls;
                    budget.take(name.len())?;
                    let before = calls.capacity();
                    calls.reserve(1);
                    budget.take((calls.capacity() - before) * size_of::<Call>())?;
                    let point = target.start_position();
                    calls.push(Call {
                        name: name.into(),
                        line: point.row + 1,
                        column: point.column + 1,
                    });
                }
                if cursor.goto_first_child() {
                    continue;
                }
            }
            if scopes.last().is_some_and(|(id, _)| *id == node.id()) {
                scopes.pop();
            }
            if owners.last().is_some_and(|(id, _, _)| *id == node.id()) {
                owners.pop();
            }
            if cursor.goto_next_sibling() {
                enter = true;
            } else if cursor.goto_parent() {
                enter = false;
            } else {
                break;
            }
        }
        Ok(out.into_boxed_slice())
    }
}

fn container(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "mod_item" | "trait_item" | "class_declaration" | "class" => {
            node.child_by_field_name("name")
        }
        "impl_item" => {
            let ty = node.child_by_field_name("type")?;
            Some(ty.child_by_field_name("type").unwrap_or(ty))
        }
        _ => None,
    }
}

fn definition(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let (name, body) = match node.kind() {
        "function_item"
        | "function_declaration"
        | "generator_function_declaration"
        | "method_definition" => (
            node.child_by_field_name("name")?,
            node.child_by_field_name("body")?,
        ),
        "field_definition" | "variable_declarator" => {
            let func = node.child_by_field_name("value")?;
            if !matches!(
                func.kind(),
                "arrow_function" | "function_expression" | "generator_function"
            ) {
                return None;
            }
            let key = if node.kind() == "field_definition" {
                "property"
            } else {
                "name"
            };
            let name = node.child_by_field_name(key)?;
            if !matches!(
                name.kind(),
                "identifier" | "property_identifier" | "private_property_identifier"
            ) {
                return None;
            }
            (name, func.child_by_field_name("body")?)
        }
        _ => return None,
    };
    (!name.is_missing() && !body.is_missing() && !body.has_error()).then_some((name, body))
}

fn extent<'a>(node: Node<'a>, source: &[u8]) -> (Node<'a>, Node<'a>) {
    let mut last = node;
    if node.kind() == "variable_declarator"
        && let Some(decl) = node.parent()
        && decl.named_child_count() == 1
    {
        last = decl;
    }
    if let Some(export) = last.parent().filter(|p| p.kind() == "export_statement") {
        last = export;
    }
    let mut first = last;
    while let Some(prev) = first.prev_named_sibling() {
        let gap = &source[prev.end_byte()..first.start_byte()];
        let text = &source[prev.byte_range()];
        let doc = text.starts_with(b"///") || text.starts_with(b"/**");
        if (prev.kind() != "attribute_item" && !doc)
            || !gap.iter().all(u8::is_ascii_whitespace)
            || gap.iter().filter(|b| **b == b'\n').count() + usize::from(text.ends_with(b"\n")) > 1
        {
            break;
        }
        first = prev;
    }
    (first, last)
}

fn callee(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() != "call_expression" {
        return None;
    }
    let mut function = node.child_by_field_name("function")?;
    loop {
        function = match function.kind() {
            "identifier"
            | "property_identifier"
            | "field_identifier"
            | "private_property_identifier" => return Some(function),
            "scoped_identifier" => function.child_by_field_name("name")?,
            "generic_function" => function.child_by_field_name("function")?,
            "field_expression" => function.child_by_field_name("field")?,
            "member_expression" => function.child_by_field_name("property")?,
            "parenthesized_expression" => function.named_child(0)?,
            _ => return None,
        };
    }
}
