//! A config file as a tree, built from parser events so that an alias is refused instead
//! of expanded. No reason quotes the file.

use yaml_rust2::{
    Yaml,
    parser::{Event, Parser},
    scanner::TScalarStyle,
};

/// The deepest nesting that is read.
const DEPTH_LIMIT: usize = 16;

const INVALID: &str = "is not valid YAML";
const NOT_A_MAPPING: &str = "is not a mapping of keys";
const ALIAS: &str = "uses a YAML alias, which usher does not expand";
const TOO_DEEP: &str = "nests deeper than usher reads";
const COMPLEX_KEY: &str = "has a key that is not a name";

/// Whether goose would load a file that was refused for `reason`.
pub(crate) fn goose_loads(reason: &str) -> bool {
    [ALIAS, TOO_DEEP, COMPLEX_KEY].contains(&reason)
}

/// One value of a file.
pub(crate) enum Node {
    Scalar(serde_json::Value),
    List(Vec<Node>),
    Table(Vec<(String, Node)>),
}

/// The top-level table of a file. An empty file is an empty table.
pub(crate) fn parse(text: &str) -> Result<Vec<(String, Node)>, &'static str> {
    let mut parser = Parser::new_from_str(text);
    loop {
        match next(&mut parser)? {
            Event::StreamStart | Event::DocumentStart => {}
            Event::StreamEnd => return Ok(Vec::new()),
            event => {
                let root = node(&mut parser, event, 0)?;
                if !matches!(next(&mut parser)?, Event::DocumentEnd)
                    || !matches!(next(&mut parser)?, Event::StreamEnd)
                {
                    return Err(INVALID);
                }
                return match root {
                    Node::Table(table) => Ok(table),
                    Node::Scalar(serde_json::Value::Null) => Ok(Vec::new()),
                    _ => Err(NOT_A_MAPPING),
                };
            }
        }
    }
}

fn next<T: Iterator<Item = char>>(parser: &mut Parser<T>) -> Result<Event, &'static str> {
    parser
        .next_token()
        .map(|(event, _)| event)
        .map_err(|_| INVALID)
}

fn node<T: Iterator<Item = char>>(
    parser: &mut Parser<T>,
    event: Event,
    depth: usize,
) -> Result<Node, &'static str> {
    if depth > DEPTH_LIMIT {
        return Err(TOO_DEEP);
    }
    match event {
        Event::Scalar(text, style, ..) => Ok(Node::Scalar(scalar(text, style))),
        Event::Alias(_) => Err(ALIAS),
        Event::SequenceStart(..) => {
            let mut items = Vec::new();
            loop {
                match next(parser)? {
                    Event::SequenceEnd => return Ok(Node::List(items)),
                    event => items.push(node(parser, event, depth + 1)?),
                }
            }
        }
        Event::MappingStart(..) => {
            let mut table: Vec<(String, Node)> = Vec::new();
            let mut names = std::collections::BTreeSet::new();
            loop {
                let name = match next(parser)? {
                    Event::MappingEnd => return Ok(Node::Table(table)),
                    Event::Scalar(text, ..) => text,
                    Event::Alias(_) => return Err(ALIAS),
                    _ => return Err(COMPLEX_KEY),
                };
                // goose's parser refuses a repeated key, so goose skips such a file.
                if !names.insert(name.clone()) {
                    return Err(INVALID);
                }
                let event = next(parser)?;
                table.push((name, node(parser, event, depth + 1)?));
            }
        }
        _ => Err(INVALID),
    }
}

/// A plain scalar takes its YAML type; a quoted or block scalar is text.
fn scalar(text: String, style: TScalarStyle) -> serde_json::Value {
    if style != TScalarStyle::Plain {
        return serde_json::Value::String(text);
    }
    match Yaml::from_str(&text) {
        Yaml::Null => serde_json::Value::Null,
        Yaml::Boolean(value) => value.into(),
        Yaml::Integer(value) => value.into(),
        real @ Yaml::Real(_) => real
            .as_f64()
            .and_then(serde_json::Number::from_f64)
            .map_or(serde_json::Value::String(text), serde_json::Value::Number),
        _ => serde_json::Value::String(text),
    }
}
