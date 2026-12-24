//! How much work an HTML message makes for a parser, counted by the parser
//! itself. A browser's rules for tags left open make some small messages
//! cost the square of their size, or grow into millions of elements, and
//! no count of tags made from outside sees every one of them.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use html5ever::interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName, local_name, ns};

/// The steps any message may take, and what each byte adds. A step is a
/// look at an open element. Ordinary mail takes three to ten a byte, and
/// this many take a tenth of a second.
const ANY: u64 = 5_000_000;
const A_BYTE: u64 = 20;

/// Whether cleaning or drawing `html` would take longer than a person
/// waits. It parses the text as the cleaner does, keeping no tree, and
/// stops as soon as the answer is yes.
pub fn too_much(html: &str) -> bool {
    let most = ANY + A_BYTE * html.len() as u64;
    crate::html::crowded(html) || steps(html, most) > most
}

fn steps(html: &str, most: u64) -> u64 {
    let taken = Rc::new(Cell::new(0));
    let mut parser = html5ever::parse_fragment(
        Counter {
            taken: Rc::clone(&taken),
            run: Cell::new(0),
        },
        ParseOpts::default(),
        QualName::new(None, ns!(html), local_name!("div")),
        Vec::new(),
        false,
    );
    let mut rest = html;
    while !rest.is_empty() && taken.get() <= most {
        let (piece, after) = rest.split_at(rest.floor_char_boundary(4096.min(rest.len())));
        parser.process(StrTendril::from(piece));
        rest = after;
    }
    taken.get()
}

struct Counter {
    taken: Rc<Cell<u64>>,
    /// How long the text being put together is so far.
    run: Cell<u64>,
}

impl Counter {
    fn step(&self) {
        self.add(1);
    }

    fn add(&self, steps: u64) {
        self.taken.set(self.taken.get() + steps);
    }

    /// Each piece put after a text costs a look at all of it, which is
    /// what a megabyte of `&a` makes of half a million pieces.
    fn put(&self, child: &NodeOrText<Rc<QualName>>) {
        match child {
            NodeOrText::AppendText(text) => {
                self.run.set(self.run.get() + text.len() as u64);
                self.add(self.run.get() / 4096);
            }
            NodeOrText::AppendNode(_) => self.run.set(0),
        }
    }

    fn node(name: QualName) -> Rc<QualName> {
        Rc::new(name)
    }

    fn nameless() -> Rc<QualName> {
        Self::node(QualName::new(None, ns!(), LocalName::from("")))
    }
}

#[derive(Debug)]
struct Name<'a>(&'a QualName);

impl ElemName for Name<'_> {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

impl TreeSink for Counter {
    type Handle = Rc<QualName>;
    type Output = ();
    type ElemName<'a> = Name<'a>;

    fn finish(self) {}
    fn parse_error(&self, _: Cow<'static, str>) {}
    fn get_document(&self) -> Self::Handle {
        Self::nameless()
    }
    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Name<'a> {
        self.step();
        Name(target)
    }
    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _: ElementFlags,
    ) -> Self::Handle {
        // An element costs the cleaner some fifty looks at one, and is
        // written out whole. One left open in a paragraph is made again,
        // attributes and all, in every paragraph after it.
        let written: usize = attrs.iter().map(|a| 20 + a.value.len()).sum();
        self.add(50 + written as u64);
        Self::node(name)
    }
    fn create_comment(&self, _: StrTendril) -> Self::Handle {
        Self::nameless()
    }
    fn create_pi(&self, _: StrTendril, _: StrTendril) -> Self::Handle {
        Self::nameless()
    }
    fn append(&self, _: &Self::Handle, child: NodeOrText<Self::Handle>) {
        self.put(&child);
    }
    fn append_based_on_parent_node(
        &self,
        _: &Self::Handle,
        _: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        self.put(&child);
    }
    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}
    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        Rc::clone(target)
    }
    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        self.step();
        Rc::ptr_eq(x, y)
    }
    fn set_quirks_mode(&self, _: QuirksMode) {}
    fn append_before_sibling(&self, _: &Self::Handle, child: NodeOrText<Self::Handle>) {
        self.put(&child);
    }
    fn add_attrs_if_missing(&self, _: &Self::Handle, _: Vec<Attribute>) {}
    fn remove_from_parent(&self, _: &Self::Handle) {}
    fn reparent_children(&self, _: &Self::Handle, _: &Self::Handle) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_built_to_cost_the_square_of_its_size_is_too_much() {
        let fonts: String = (0..900).map(|i| format!("<font size={i}>")).collect();
        for html in [
            "<div>".repeat(20_000),
            "<div></b>".repeat(20_000),
            "<div></zz>".repeat(20_000),
            "<b></i>".repeat(20_000),
            format!("<svg><style>{}", "<div>".repeat(20_000)),
            // Each paragraph opens the tags left open before it again.
            format!(
                "<p><b style=\"color:red;{}\">{}",
                "a".repeat(50_000),
                "<p>x".repeat(5_000)
            ),
            format!(
                "<p>{}{}",
                (0..1_000).map(|i| format!("<b a{i}>")).collect::<String>(),
                "<p>x".repeat(2_325)
            ),
            "&a".repeat(500_000),
            format!("<div>{fonts}</div>{}", "<div>x</div>".repeat(3_000)),
        ] {
            assert!(too_much(&html), "{}", &html[..40]);
        }
    }

    #[test]
    fn long_mail_with_tags_left_open_is_not() {
        let nested = "<table width=100%><tr><td>".repeat(40);
        let card =
            "<tr><td><table><tr><td><p><a href=x><font>x</font></a></td></tr></table></td></tr>";
        for html in [
            format!(
                "<table>{}</table>",
                "<TR><TD><FONT face=arial>x".repeat(20_000)
            ),
            format!("{nested}{}", card.repeat(10_000)),
            "<a name=x>".repeat(20_000),
            format!("<pre>{}", "a log line &lt;main&gt; of some words\n".repeat(20_000)),
            format!("<img src=\"data:image/png;base64,{}\">", "iVBOR/w0K".repeat(500_000)),
            "<p class=MsoNormal style='margin:0cm;font-size:11.0pt;font-family:\"Calibri\",sans-serif'>\
             <span lang=PT style='color:#1F497D'>Bom dia,<o:p></o:p></span></p>"
                .repeat(8_000),
            "<p>one<br>two<li>three".repeat(50_000),
            "<table><tbody><tr><td><div>x</table>".repeat(5_000),
            "<blockquote><div>said".repeat(60) + &"<p>x</p>".repeat(20_000),
        ] {
            let taken = steps(&html, u64::MAX);
            assert!(!too_much(&html), "{taken} steps: {}", &html[..40]);
        }
    }
}
