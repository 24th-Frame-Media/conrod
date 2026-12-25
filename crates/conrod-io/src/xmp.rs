//! The XMP sidecar beside a photo: what it says of the photo, and how to have
//! it say something else.
//!
//! Other programs keep their own things in the same file: Lightroom and Camera
//! Raw their develop settings, darktable its history, Greycard its flag. So
//! [`changed`] cuts out the properties it is about and splices in what they are
//! to say, and every other byte stays as it was. A packet it cannot read, or
//! that reads differently afterwards, is an error and never a guess.

use std::fmt::Write;
use std::ops::Range;

use roxmltree::{Document, Node};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMLNS: &str = "http://www.w3.org/XML/1998/namespace";
const META: &str = "adobe:ns:meta/";

/// A property Conrod writes, in the order its own packets have them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    /// The keywords (`dc:subject`).
    Keywords,
    /// The keywords again, where Lightroom keeps them with their parents
    /// (`lr:hierarchicalSubject`).
    Paths,
    Caption,
    Rating,
    Label,
    /// Greycard's own `pick` or `reject`: XMP has no property for a pick.
    Flag,
}

impl Prop {
    pub const ALL: [Prop; 6] = [
        Prop::Keywords,
        Prop::Paths,
        Prop::Caption,
        Prop::Rating,
        Prop::Label,
        Prop::Flag,
    ];

    /// Its namespace, the prefix that goes by, and its name.
    fn names(self) -> (&'static str, &'static str, &'static str) {
        const DC: &str = "http://purl.org/dc/elements/1.1/";
        const XMP: &str = "http://ns.adobe.com/xap/1.0/";
        match self {
            Prop::Keywords => (DC, "dc", "subject"),
            Prop::Paths => (
                "http://ns.adobe.com/lightroom/1.0/",
                "lr",
                "hierarchicalSubject",
            ),
            Prop::Caption => (DC, "dc", "description"),
            Prop::Rating => (XMP, "xmp", "Rating"),
            Prop::Label => (XMP, "xmp", "Label"),
            Prop::Flag => ("https://greycard.org/ns/1.0/", "greycard", "Flag"),
        }
    }

    fn of(namespace: Option<&str>, name: &str) -> Option<Prop> {
        Prop::ALL.into_iter().find(|prop| {
            let (uri, _, own) = prop.names();
            namespace == Some(uri) && name == own
        })
    }

    fn is_list(self) -> bool {
        matches!(self, Prop::Keywords | Prop::Paths)
    }

    /// Whether this says that there is no such value, in place of one.
    fn is_bare(self, say: &Say) -> bool {
        !self.is_list() && self != Prop::Caption && say.is_empty()
    }
}

/// What a property says: one value, or a list for the keywords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Say {
    Text(String),
    List(Vec<String>),
}

impl Say {
    fn is_empty(&self) -> bool {
        match self {
            Say::Text(text) => text.is_empty(),
            Say::List(items) => items.is_empty(),
        }
    }
}

/// What a packet says of the photo. A property that is not there is `None`,
/// which is not the same as one that is there and empty: a program that read
/// the old value keeps it on silence and drops it on an empty property. An
/// empty value stands as an attribute, since Greycard passes over an empty
/// element.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packet {
    pub keywords: Option<Vec<String>>,
    pub paths: Option<Vec<String>>,
    pub caption: Option<String>,
    pub rating: Option<String>,
    pub label: Option<String>,
    pub flag: Option<String>,
    /// Everything in it that is none of these, as a name and its words.
    pub(crate) others: Vec<(String, String)>,
    /// The program that wrote it last, as it calls itself (`x:xmptk`).
    pub toolkit: String,
}

impl Packet {
    /// Whether another program keeps something of its own in it.
    pub fn has_others(&self) -> bool {
        !self.others.is_empty()
    }

    fn says(&self, prop: Prop) -> Option<Say> {
        let text = |text: &Option<String>| text.clone().map(Say::Text);
        let list = |list: &Option<Vec<String>>| list.clone().map(Say::List);
        match prop {
            Prop::Keywords => list(&self.keywords),
            Prop::Paths => list(&self.paths),
            Prop::Caption => text(&self.caption),
            Prop::Rating => text(&self.rating),
            Prop::Label => text(&self.label),
            Prop::Flag => text(&self.flag),
        }
    }

    /// Have it say this too, as [`changed`] has a file say it.
    pub fn put(&mut self, prop: Prop, say: Say) {
        match (prop, say) {
            (Prop::Keywords, Say::List(items)) => self.keywords = Some(items),
            (Prop::Paths, Say::List(items)) => self.paths = Some(items),
            (Prop::Caption, Say::Text(text)) => self.caption = Some(text),
            (Prop::Rating, Say::Text(text)) => self.rating = Some(text),
            (Prop::Label, Say::Text(text)) => self.label = Some(text),
            (Prop::Flag, Say::Text(text)) => self.flag = Some(text),
            _ => {}
        }
    }

    /// The packet as Conrod writes one from scratch.
    pub fn text(&self) -> String {
        let mut out = String::from(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <rdf:Description rdf:about=\"\"",
        );
        for prop in [Prop::Keywords, Prop::Paths, Prop::Rating, Prop::Flag] {
            // Greycard's name only where Greycard is spoken to.
            if prop != Prop::Flag || self.flag.is_some() {
                let (uri, prefix, _) = prop.names();
                let _ = write!(out, " xmlns:{prefix}=\"{uri}\"");
            }
        }
        let said = |prop: Prop| self.says(prop).map(|say| (prop, say));
        for (prop, _) in Prop::ALL
            .into_iter()
            .filter_map(said)
            .filter(|(p, s)| p.is_bare(s))
        {
            let (_, prefix, name) = prop.names();
            let _ = write!(out, " {prefix}:{name}=\"\"");
        }
        out.push_str(">\n");
        for (prop, say) in Prop::ALL
            .into_iter()
            .filter_map(said)
            .filter(|(p, s)| !p.is_bare(s))
        {
            let (_, prefix, name) = prop.names();
            let tag = format!("{prefix}:{name}");
            match say {
                Say::List(items) => {
                    let _ = writeln!(out, "   <{tag}><rdf:Bag>");
                    for item in items {
                        let _ = writeln!(out, "    <rdf:li>{}</rdf:li>", escaped(&item));
                    }
                    let _ = writeln!(out, "   </rdf:Bag></{tag}>");
                }
                Say::Text(text) if prop == Prop::Caption => {
                    let _ = writeln!(
                        out,
                        "   <{tag}><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></{tag}>",
                        escaped(&text)
                    );
                }
                Say::Text(text) => {
                    let _ = writeln!(out, "   <{tag}>{}</{tag}>", escaped(&text));
                }
            }
        }
        out.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n");
        out
    }
}

/// `value` as it stands in XML. XML 1.0 cannot carry most control characters,
/// so those are left out.
fn escaped(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            _ => out.push(character),
        }
    }
    out
}

/// As [`escaped`], for an attribute, where a bare line break would be read
/// back as a space.
fn escaped_attribute(value: &str) -> String {
    escaped(value)
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;")
}

/// The blocks that hold a packet's properties.
fn descriptions<'a, 'input>(doc: &'a Document<'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    doc.descendants()
        .filter(|node| node.has_tag_name((RDF, "RDF")))
        .flat_map(|rdf| rdf.children())
        .filter(|node| node.has_tag_name((RDF, "Description")))
}

fn all_text(node: Node) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|text| text.text())
        .collect()
}

/// The items of the list in `node`, or its own words when it holds no list.
fn items(node: Node) -> Vec<String> {
    let container = node.children().find(|child| {
        ["Bag", "Seq", "Alt"]
            .iter()
            .any(|kind| child.has_tag_name((RDF, *kind)))
    });
    let Some(container) = container else {
        let own = all_text(node);
        return Some(own.trim().to_string())
            .filter(|own| !own.is_empty())
            .into_iter()
            .collect();
    };
    container
        .children()
        .filter(|child| child.has_tag_name((RDF, "li")))
        .map(all_text)
        .collect()
}

/// The caption without a language of its own, else the first there is.
fn caption(node: Node) -> String {
    let default = node.descendants().find(|li| {
        li.has_tag_name((RDF, "li")) && li.attribute((XMLNS, "lang")) == Some("x-default")
    });
    match default {
        Some(li) => all_text(li),
        None => items(node).into_iter().next().unwrap_or_default(),
    }
}

/// Read a packet.
pub fn read(text: &str) -> Result<Packet, String> {
    let doc = Document::parse(text).map_err(|e| format!("The XMP cannot be read: {e}"))?;
    Ok(read_doc(&doc))
}

fn read_doc(doc: &Document) -> Packet {
    let mut packet = Packet {
        toolkit: doc
            .root_element()
            .attribute((META, "xmptk"))
            .unwrap_or_default()
            .to_string(),
        ..Packet::default()
    };
    let other = |namespace: Option<&str>, name: &str| format!("{}{name}", namespace.unwrap_or(""));
    for block in descriptions(doc) {
        for attribute in block.attributes() {
            let (namespace, name) = (attribute.namespace(), attribute.name());
            match Prop::of(namespace, name) {
                Some(prop) if prop.is_list() => {
                    packet.put(prop, Say::List(vec![attribute.value().to_string()]));
                }
                Some(prop) => packet.put(prop, Say::Text(attribute.value().to_string())),
                None if namespace == Some(RDF) => {}
                None => packet
                    .others
                    .push((other(namespace, name), attribute.value().to_string())),
            }
        }
        for child in block.children().filter(Node::is_element) {
            let (namespace, name) = (child.tag_name().namespace(), child.tag_name().name());
            match Prop::of(namespace, name) {
                Some(Prop::Caption) => packet.put(Prop::Caption, Say::Text(caption(child))),
                Some(prop) if prop.is_list() => packet.put(prop, Say::List(items(child))),
                Some(prop) => {
                    packet.put(prop, Say::Text(all_text(child).trim().to_string()));
                }
                None => packet
                    .others
                    .push((other(namespace, name), all_text(child))),
            }
        }
    }
    packet
}

/// `range` with the white space before it, so that what is cut out leaves no
/// gap behind.
fn with_gap(text: &str, range: Range<usize>) -> Range<usize> {
    let kept = text[..range.start].trim_end().len();
    kept..range.end
}

/// The start tag of the element that begins `source`, without its closing
/// `>` or `/>`.
fn start_tag(source: &str) -> &str {
    let mut quote = None;
    for (at, character) in source.char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, '>') => return source[..at].trim_end_matches('/').trim_end(),
            _ => {}
        }
    }
    source
}

/// An element: `head` is its start tag without the end, `tag` its name.
fn element(head: &str, tag: &str, rdf: &str, prop: Prop, say: &Say, others: &str) -> String {
    let body = match say {
        Say::Text(text) if prop == Prop::Caption => format!(
            "\n    <{rdf}:Alt>\n     <{rdf}:li xml:lang=\"x-default\">{}</{rdf}:li>{others}\n    </{rdf}:Alt>\n   ",
            escaped(text)
        ),
        Say::Text(text) => escaped(text),
        Say::List(items) if items.is_empty() => format!("\n    <{rdf}:Bag/>\n   "),
        Say::List(items) => {
            let rows: String = items
                .iter()
                .map(|item| format!("\n     <{rdf}:li>{}</{rdf}:li>", escaped(item)))
                .collect();
            format!("\n    <{rdf}:Bag>{rows}\n    </{rdf}:Bag>\n   ")
        }
    };
    format!("{head}>{body}</{tag}>")
}

/// The captions in other languages, as they stand in the file.
fn other_captions(text: &str, node: Node) -> String {
    node.descendants()
        .filter(|li| li.has_tag_name((RDF, "li")))
        .filter(|li| {
            li.attribute((XMLNS, "lang"))
                .is_some_and(|lang| lang != "x-default")
        })
        .map(|li| format!("\n     {}", &text[li.range()]))
        .collect()
}

/// `text` with these properties saying what they are given and nothing else
/// changed. One that is to say nothing stays, empty (see [`Packet`]).
pub fn changed(text: &str, say: &[(Prop, Say)]) -> Result<String, String> {
    let doc = Document::parse(text).map_err(|e| format!("The XMP cannot be read: {e}"))?;
    let first = descriptions(&doc)
        .next()
        .ok_or("The XMP has no place for a photo's words")?;
    let rdf = first
        .lookup_prefix(RDF)
        .ok_or("The XMP does not name RDF the usual way")?;
    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    let mut fresh = String::new();
    let mut bare = String::new();
    for (prop, say) in say {
        let mut said = false;
        for block in descriptions(&doc) {
            let own =
                |namespace: Option<&str>, name: &str| Prop::of(namespace, name) == Some(*prop);
            for attribute in block.attributes().filter(|a| own(a.namespace(), a.name())) {
                match say {
                    Say::Text(words) if !said && *prop != Prop::Caption => {
                        cuts.push((attribute.range_value(), escaped_attribute(words)));
                        said = true;
                    }
                    _ => cuts.push((with_gap(text, attribute.range()), String::new())),
                }
            }
            for node in block
                .children()
                .filter(|n| n.is_element() && own(n.tag_name().namespace(), n.tag_name().name()))
            {
                if said || prop.is_bare(say) {
                    cuts.push((with_gap(text, node.range()), String::new()));
                    continue;
                }
                if node.attributes().len() > 0 {
                    return Err(
                        "The XMP has a property written in a way Conrod does not know".into(),
                    );
                }
                let source = &text[node.range()];
                let head = start_tag(source);
                let tag: String = head[1..]
                    .chars()
                    .take_while(|c| !c.is_whitespace())
                    .collect();
                let others = if *prop == Prop::Caption {
                    other_captions(text, node)
                } else {
                    String::new()
                };
                cuts.push((node.range(), element(head, &tag, rdf, *prop, say, &others)));
                said = true;
            }
        }
        if !said {
            let (uri, prefix, name) = prop.names();
            let (tag, named) = match first.lookup_prefix(uri) {
                Some(known) => (format!("{known}:{name}"), String::new()),
                None => (
                    format!("{prefix}:{name}"),
                    format!(" xmlns:{prefix}=\"{uri}\""),
                ),
            };
            if prop.is_bare(say) {
                let _ = write!(bare, "{named} {tag}=\"\"");
                continue;
            }
            fresh.push_str("\n   ");
            fresh.push_str(&element(
                &format!("<{tag}{named}"),
                &tag,
                rdf,
                *prop,
                say,
                "",
            ));
        }
    }
    let range = first.range();
    let source = &text[range.clone()];
    let head = start_tag(source);
    let opened = range.start + head.len();
    match source.rfind("</").filter(|_| !source.ends_with("/>")) {
        // After its last property, its end tag staying on its own line.
        Some(end) => {
            let at = range.start + source[..end].trim_end().len();
            cuts.push((opened..opened, bare));
            cuts.push((at..at, fresh));
        }
        None if fresh.is_empty() => cuts.push((opened..opened, bare)),
        None => {
            let tag: String = head[1..]
                .chars()
                .take_while(|c| !c.is_whitespace())
                .collect();
            cuts.push((opened..range.end, format!("{bare}>{fresh}\n  </{tag}>")));
        }
    }
    cuts.sort_by_key(|(range, _)| (range.start, range.end));
    let returns = text.contains("\r\n");
    let mut out = String::with_capacity(text.len() + 256);
    let mut at = 0;
    for (range, words) in &cuts {
        if range.start < at {
            return Err("The XMP has two properties in one place".into());
        }
        out.push_str(&text[at..range.start]);
        if returns {
            out.push_str(&words.replace('\n', "\r\n"));
        } else {
            out.push_str(words);
        }
        at = range.end;
    }
    out.push_str(&text[at..]);

    // Read it back: it says what it was to say, and all else it said before.
    let mut wanted = read_doc(&doc);
    for (prop, say) in say {
        wanted.put(*prop, say.clone());
    }
    if read(&out)? != wanted {
        return Err("The XMP would not say what it should".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sidecar as Lightroom Classic writes one: its own settings as
    /// attributes and elements around ours.
    const LIGHTROOM: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000 1.000000, 0000/00/00-00:00:00        ">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="3"
   xmp:Label="Blue"
   crs:Version="15.4"
   crs:Exposure2012="+0.35">
   <dc:subject>
    <rdf:Bag>
     <rdf:li>Bathurst</rdf:li>
     <rdf:li>Falcon</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>Places|Bathurst</rdf:li>
     <rdf:li>Falcon</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <dc:description>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">Up the hill</rdf:li>
     <rdf:li xml:lang="de-DE">Den Berg hinauf</rdf:li>
    </rdf:Alt>
   </dc:description>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;

    fn text(words: &str) -> Say {
        Say::Text(words.into())
    }

    fn list(items: &[&str]) -> Say {
        Say::List(items.iter().map(|item| item.to_string()).collect())
    }

    #[test]
    fn a_lightroom_sidecar_reads_as_it_was_meant() {
        let packet = read(LIGHTROOM).unwrap();
        assert_eq!(packet.rating.as_deref(), Some("3"));
        assert_eq!(packet.label.as_deref(), Some("Blue"));
        assert_eq!(
            packet.keywords,
            Some(vec!["Bathurst".into(), "Falcon".into()])
        );
        assert_eq!(
            packet.paths,
            Some(vec!["Places|Bathurst".into(), "Falcon".into()])
        );
        assert_eq!(packet.caption.as_deref(), Some("Up the hill"));
        assert_eq!(packet.flag, None);
        assert!(packet.has_others(), "Camera Raw's settings are in it");
        assert!(packet.toolkit.starts_with("Adobe XMP Core"));
    }

    #[test]
    fn a_changed_star_is_one_character_and_nothing_else() {
        let out = changed(LIGHTROOM, &[(Prop::Rating, text("5"))]).unwrap();
        assert_eq!(
            out,
            LIGHTROOM.replace("xmp:Rating=\"3\"", "xmp:Rating=\"5\"")
        );
    }

    #[test]
    fn a_change_keeps_what_other_programs_wrote() {
        let out = changed(
            LIGHTROOM,
            &[
                (Prop::Keywords, list(&["Bathurst", "Ford & Falcon <GT>"])),
                (Prop::Caption, text("Over \"the\" top")),
                (Prop::Label, text("")),
                (Prop::Flag, text("pick")),
            ],
        )
        .unwrap();
        let packet = read(&out).unwrap();
        assert_eq!(
            packet.keywords,
            Some(vec!["Bathurst".into(), "Ford & Falcon <GT>".into()])
        );
        assert_eq!(packet.caption.as_deref(), Some("Over \"the\" top"));
        assert_eq!(
            packet.label.as_deref(),
            Some(""),
            "taken back, not left out"
        );
        assert!(out.contains("xmp:Label=\"\""), "{out}");
        assert_eq!(packet.flag.as_deref(), Some("pick"));
        assert_eq!(packet.rating.as_deref(), Some("3"));
        for kept in [
            "crs:Exposure2012=\"+0.35\"",
            "<rdf:li>255, 255</rdf:li>",
            "<rdf:li xml:lang=\"de-DE\">Den Berg hinauf</rdf:li>",
            "<rdf:li>Places|Bathurst</rdf:li>",
        ] {
            assert!(out.contains(kept), "{kept} stays:\n{out}");
        }
        assert!(
            out.contains("<greycard:Flag xmlns:greycard=\"https://greycard.org/ns/1.0/\">pick</greycard:Flag>"),
            "{out}"
        );
        // Once more: the names are there now, and nothing is said twice.
        let again = changed(&out, &[(Prop::Flag, text("reject"))]).unwrap();
        assert_eq!(again.matches("greycard:Flag").count(), 2, "{again}");
        assert_eq!(read(&again).unwrap().flag.as_deref(), Some("reject"));
    }

    #[test]
    fn a_sidecar_of_attributes_alone_opens_up_for_a_list() {
        let bare = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
            <rdf:Description rdf:about='' xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:Rating='2' /></rdf:RDF></x:xmpmeta>";
        let out = changed(
            bare,
            &[
                (Prop::Keywords, list(&["Porsche"])),
                (Prop::Rating, text("4")),
            ],
        )
        .unwrap();
        let packet = read(&out).unwrap();
        assert_eq!(packet.rating.as_deref(), Some("4"));
        assert_eq!(packet.keywords, Some(vec!["Porsche".into()]));
        assert!(!packet.has_others());
    }

    #[test]
    fn exiftools_blocks_are_changed_where_they_stand() {
        let exiftool = "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>\n\
<x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.64'>\n\
<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n\n \
<rdf:Description rdf:about=''\n  xmlns:dc='http://purl.org/dc/elements/1.1/'>\n  <dc:subject>\n   <rdf:Bag>\n    <rdf:li>Porsche</rdf:li>\n   </rdf:Bag>\n  </dc:subject>\n </rdf:Description>\n\n \
<rdf:Description rdf:about=''\n  xmlns:xmp='http://ns.adobe.com/xap/1.0/'>\n  <xmp:Label>Blue</xmp:Label>\n  <xmp:Rating>4</xmp:Rating>\n </rdf:Description>\n\
</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end='w'?>";
        let packet = read(exiftool).unwrap();
        assert!(!packet.has_others());
        assert_eq!(packet.toolkit, "Image::ExifTool 13.64");
        let out = changed(
            exiftool,
            &[(Prop::Rating, text("-1")), (Prop::Keywords, list(&[]))],
        )
        .unwrap();
        assert!(out.contains("<xmp:Rating>-1</xmp:Rating>"), "{out}");
        assert!(out.contains("<rdf:Bag/>"), "{out}");
        assert_eq!(read(&out).unwrap().keywords, Some(vec![]));
        assert!(out.contains("<xmp:Label>Blue</xmp:Label>"));
    }

    /// Greycard takes nothing from `<xmp:Label/>`, so a label that goes stands
    /// as an empty attribute.
    #[test]
    fn a_value_that_goes_leaves_an_empty_attribute() {
        let ours = Packet {
            keywords: Some(vec!["12".into()]),
            rating: Some("4".into()),
            label: Some("Blue".into()),
            ..Packet::default()
        }
        .text();
        let out = changed(&ours, &[(Prop::Label, text("")), (Prop::Caption, text(""))]).unwrap();
        assert!(!out.contains("<xmp:Label"), "{out}");
        assert!(out.contains(" xmp:Label=\"\">"), "{out}");
        assert!(
            out.contains("<rdf:li xml:lang=\"x-default\"></rdf:li>"),
            "{out}"
        );
        assert_eq!(read(&out).unwrap().label.as_deref(), Some(""));
        // And comes back where it stood.
        let back = changed(&out, &[(Prop::Label, text("Red"))]).unwrap();
        assert!(back.contains(" xmp:Label=\"Red\">"), "{back}");
        let mut fresh = read(&ours).unwrap();
        fresh.put(Prop::Label, text(""));
        assert_eq!(read(&fresh.text()).unwrap(), fresh);

        let closed = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
            <rdf:Description rdf:about='' xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:Rating='2'/></rdf:RDF></x:xmpmeta>";
        let out = changed(closed, &[(Prop::Label, text(""))]).unwrap();
        assert!(out.contains("xmp:Rating='2' xmp:Label=\"\"/>"), "{out}");
    }

    #[test]
    fn a_file_with_windows_line_ends_keeps_them() {
        let windows = LIGHTROOM.replace('\n', "\r\n");
        let out = changed(&windows, &[(Prop::Keywords, list(&["12", "Porsche"]))]).unwrap();
        assert_eq!(out.matches('\n').count(), out.matches("\r\n").count());
        assert_eq!(
            read(&out).unwrap().keywords,
            Some(vec!["12".into(), "Porsche".into()])
        );
    }

    #[test]
    fn a_property_said_twice_is_said_once_afterwards() {
        let twice = LIGHTROOM.replace(
            "   <dc:subject>",
            "   <xmp:Rating>2</xmp:Rating>\n   <dc:subject>",
        );
        let out = changed(&twice, &[(Prop::Rating, text("5"))]).unwrap();
        assert_eq!(
            out,
            LIGHTROOM.replace("xmp:Rating=\"3\"", "xmp:Rating=\"5\"")
        );
    }

    #[test]
    fn what_cannot_be_read_is_never_written() {
        assert!(read("not xml").is_err());
        assert!(changed("<a><b></a>", &[(Prop::Rating, text("1"))]).is_err());
        assert!(changed(
            "<x:xmpmeta xmlns:x='adobe:ns:meta/'/>",
            &[(Prop::Rating, text("1"))]
        )
        .is_err());
    }

    #[test]
    fn a_packet_of_our_own_reads_back_to_the_same_bytes() {
        let packet = Packet {
            keywords: Some(vec!["12".into(), "#12".into(), "A&B <team>".into()]),
            paths: Some(vec!["12".into(), "#12".into(), "A&B <team>".into()]),
            caption: Some("Caption \"quoted\"".into()),
            rating: Some("4".into()),
            label: Some("Green".into()),
            flag: Some("pick".into()),
            ..Packet::default()
        };
        let out = packet.text();
        let back = read(&out).unwrap();
        assert_eq!(back, packet);
        assert_eq!(back.text(), out);
        let bare = Packet {
            rating: Some("4".into()),
            ..Packet::default()
        }
        .text();
        assert!(!bare.contains("greycard"), "{bare}");
        assert!(!bare.contains("dc:subject"), "{bare}");
    }
}
