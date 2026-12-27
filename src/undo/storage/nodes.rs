//! Restore saved nodes directly into the arena. Reading every children
//! array as a separate RawValue would scan a long paragraph once for
//! each of its ancestors. Instead, pause only at a bounded stack depth.
use crate::ast::{Document, NodeId, Syntax};
use crate::parser::MAX_BLOCK_DEPTH;
use serde::de::{DeserializeSeed, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::borrow::Cow;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Document,
    Block,
    Property,
    Text,
}

// Most saved fields are slices of the JSON input. Only escaped strings
// need their own decoded buffer.
#[derive(Deserialize)]
struct Field<'a>(#[serde(borrow)] Cow<'a, str>);

impl Field<'_> {
    fn text(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum Member {
    Type,
    Tag,
    Args,
    IsBeginVariant,
    Key,
    Value,
    Text,
    Children,
    #[serde(other)]
    Other,
}

#[derive(Default)]
struct Node<'a> {
    kind: Option<Kind>,
    tag: Option<Field<'a>>,
    args: Option<Field<'a>>,
    is_begin_variant: Option<bool>,
    key: Option<Field<'a>>,
    value: Option<Field<'a>>,
    text: Option<Field<'a>>,
}

impl Node<'_> {
    fn syntax(&self, depth: usize, children: bool) -> Option<Syntax<'_>> {
        Some(match self.kind.as_ref()? {
            Kind::Document if children => Syntax::Document,
            // A legacy block may omit its empty children array.
            Kind::Block if depth < MAX_BLOCK_DEPTH => Syntax::Block {
                tag: self.tag.as_ref()?.text(),
                args: self.args.as_ref().map(Field::text),
                is_begin_variant: self.is_begin_variant?,
            },
            Kind::Property if !children => Syntax::Property {
                key: self.key.as_ref()?.text(),
                value: self.value.as_ref().map(Field::text),
            },
            Kind::Text if !children => Syntax::Text(self.text.as_ref()?.text()),
            _ => return None,
        })
    }
}

type Pending<'de> = Vec<(NodeId, &'de RawValue, usize)>;

struct Restore<'a, 'de> {
    doc: &'a mut Document,
    pending: &'a mut Pending<'de>,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Restore<'_, 'de> {
    type Value = Vec<NodeId>;

    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<Self::Value, D::Error> {
        input.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Restore<'_, 'de> {
    type Value = Vec<NodeId>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an array of saved LyX nodes")
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut input: A) -> Result<Self::Value, A::Error> {
        let mut ids = Vec::new();
        while let Some(id) = input.next_element_seed(&mut self)? {
            ids.push(id);
        }
        Ok(ids)
    }
}

impl<'de> DeserializeSeed<'de> for &mut Restore<'_, 'de> {
    type Value = NodeId;

    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<NodeId, D::Error> {
        input.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for &mut Restore<'_, 'de> {
    type Value = NodeId;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a saved LyX node")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<NodeId, A::Error> {
        let mut node = Node::default();
        let mut children = None;
        let mut deferred = None;
        let mut seen = 0_u16;
        while let Some(member) = input.next_key::<Member>()? {
            if !matches!(member, Member::Other) {
                // A null optional field still counts as present.
                let bit = 1 << member as u8;
                if seen & bit != 0 {
                    return Err(A::Error::custom("duplicate snapshot field"));
                }
                seen |= bit;
            }
            match member {
                Member::Type => node.kind = Some(input.next_value()?),
                Member::Tag => node.tag = input.next_value()?,
                Member::Args => node.args = input.next_value()?,
                Member::IsBeginVariant => node.is_begin_variant = input.next_value()?,
                Member::Key => node.key = input.next_value()?,
                Member::Value => node.value = input.next_value()?,
                Member::Text => node.text = input.next_value()?,
                Member::Other => {
                    input.next_value::<IgnoredAny>()?;
                }
                Member::Children => {
                    let depth = self.depth + 1;
                    if depth > MAX_BLOCK_DEPTH {
                        return Err(A::Error::custom(
                            "snapshot nesting exceeds the LyX document limit",
                        ));
                    }
                    // Each level uses both an object and an array. Leave
                    // room for debug builds and serde_json's depth limit.
                    if depth.is_multiple_of(24) {
                        deferred = Some(input.next_value()?);
                    } else {
                        children = Some(input.next_value_seed(Restore {
                            doc: self.doc,
                            pending: self.pending,
                            depth,
                        })?);
                    }
                }
            }
        }
        // Fields can appear in any order. Children often come before type.
        let kind = node
            .syntax(self.depth, children.is_some() || deferred.is_some())
            .ok_or_else(|| A::Error::custom("invalid snapshot node"))?;
        let id = self.doc.alloc_syntax(kind);
        if let Some(ids) = children {
            self.doc.set_children(id, ids);
        }
        if let Some(nested) = deferred {
            self.pending.push((id, nested, self.depth + 1));
        }
        Ok(id)
    }
}

pub(super) fn restore(
    doc: &mut Document,
    children: &RawValue,
    depth: usize,
) -> Option<Vec<NodeId>> {
    if depth > MAX_BLOCK_DEPTH {
        return None;
    }
    let mut pending = Vec::new();
    let roots = decode(doc, &mut pending, children, depth)?;
    while let Some((parent, children, depth)) = pending.pop() {
        let ids = decode(doc, &mut pending, children, depth)?;
        doc.set_children(parent, ids);
    }
    Some(roots)
}

fn decode<'a>(
    doc: &mut Document,
    pending: &mut Pending<'a>,
    value: &'a RawValue,
    depth: usize,
) -> Option<Vec<NodeId>> {
    serde_json::Deserializer::from_str(value.get())
        .deserialize_seq(Restore {
            doc,
            pending,
            depth,
        })
        .ok()
}
