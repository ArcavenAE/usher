//! A config file as a tree, built from parser events so that an alias is refused instead
//! of expanded. No reason quotes the file.

use serde_json::Value;
use yaml_rust2::{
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
const TAGGED: &str = "has a YAML tag on a key, list or table, which usher does not read";

/// Whether goose would load a file that was refused for `reason`.
pub(crate) fn goose_loads(reason: &str) -> bool {
    [ALIAS, TOO_DEEP, COMPLEX_KEY, TAGGED].contains(&reason)
}

/// One value of a file.
pub(crate) enum Node {
    /// `None` where goose may read the text differently.
    Scalar(Option<Value>),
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
                    Node::Scalar(Some(Value::Null)) => Ok(Vec::new()),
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
        Event::Scalar(text, style, _, tag) => Ok(Node::Scalar(scalar(text, style, tag.is_some()))),
        Event::Alias(_) => Err(ALIAS),
        Event::SequenceStart(_, Some(_)) | Event::MappingStart(_, Some(_)) => Err(TAGGED),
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
                    Event::Scalar(text, _, _, None) => text,
                    Event::Scalar(..) => return Err(TAGGED),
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

/// The value goose would read, or `None` where its parser may type the text another way.
/// A quoted or block scalar is text. A plain one is shown only in the forms every YAML
/// reader agrees on: null, the two booleans, a decimal integer without a leading zero, a
/// short decimal fraction, and text that does not look like a number.
fn scalar(text: String, style: TScalarStyle, tagged: bool) -> Option<Value> {
    if tagged {
        return None;
    }
    if style != TScalarStyle::Plain {
        return Some(Value::String(text));
    }
    match text.as_str() {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Value::Null),
        "true" | "True" | "TRUE" => return Some(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Value::Bool(false)),
        _ => {}
    }
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let whole = |part: &str| digits(part) && (part == "0" || !part.starts_with('0'));
    let unsigned = text.strip_prefix('-').unwrap_or(&text);
    if whole(unsigned) {
        return text
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| text.parse::<u64>().map(Value::from))
            .ok();
    }
    if let Some((left, right)) = unsigned.split_once('.')
        && whole(left)
        && digits(right)
        && left.len() + right.len() <= 15
    {
        return text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number);
    }
    // Anything else that a reader could take for a number.
    let body = text.trim_start_matches(['+', '-']).to_ascii_lowercase();
    let radix = ["0x", "0o", "0b"].iter().any(|p| body.starts_with(p));
    let special = matches!(body.as_str(), ".inf" | ".nan");
    let numeric = body.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && (body.replace('_', "").parse::<f64>().is_ok()
            || body.bytes().all(|b| b.is_ascii_digit() || b == b'_'));
    (!radix && !special && !numeric).then_some(Value::String(text))
}
