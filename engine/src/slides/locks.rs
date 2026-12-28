//! noSelect is an authoring aid. It must not affect visibility, printing,
//! hyperlink playback or the ability to write edits made before locking.
use super::*;

const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SelectionLock {
    #[default]
    Off,
    On,
    // Unsupported frames and read-only artwork are not user locks.
    Fixed,
}

fn tags(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "sp" => ("cNvSpPr", "spLocks"),
        "pic" => ("cNvPicPr", "picLocks"),
        "grpSp" => ("cNvGrpSpPr", "grpSpLocks"),
        "cxnSp" => ("cNvCxnSpPr", "cxnSpLocks"),
        "graphicFrame" => ("cNvGraphicFramePr", "graphicFrameLocks"),
        _ => return None,
    })
}
fn properties<'a>(shape: Node<'a, 'a>) -> Option<(Node<'a, 'a>, &'static str)> {
    let (parent, tag) = tags(shape.tag_name().name())?;
    Some((child(drawing::nv(shape)?, parent)?, tag))
}

impl Shape {
    pub(super) fn read_selection_lock(&mut self, n: Node) {
        let Some((props, name)) = properties(n) else {
            self.selection_lock = SelectionLock::Fixed;
            return;
        };
        let locked =
            child(props, name).is_some_and(|node| theme::flag(node, "noSelect") == Some(true));
        if !self.can_edit_metadata() || self.footer.is_some() {
            self.selection_lock = SelectionLock::Fixed;
        } else if locked {
            self.selection_lock = SelectionLock::On;
        }
        if locked {
            Arc::make_mut(&mut self.design).locked = true;
        }
    }
    pub fn object_locked(&self) -> bool {
        self.selection_lock == SelectionLock::On
    }
    pub fn can_lock_object(&self) -> bool {
        self.selection_lock != SelectionLock::Fixed
            && self.footer.is_none()
            && (self.can_edit_metadata() || self.object_locked())
    }
    pub fn set_object_locked(&mut self, locked: bool) -> bool {
        if !self.can_lock_object() || locked == self.object_locked() {
            return false;
        }
        self.selection_lock = if locked {
            SelectionLock::On
        } else {
            SelectionLock::Off
        };
        Arc::make_mut(&mut self.design).locked = locked;
        true
    }
    pub fn can_toggle_visibility(&self) -> bool {
        self.can_edit_metadata() || self.object_locked()
    }
    pub(super) fn nv_properties(&self, kind: &str, attrs: &str) -> String {
        let (node, name) = tags(kind).expect("native object kind");
        if self.object_locked() {
            format!(r#"<p:{node}{attrs}><a:{name} noSelect="1"/></p:{node}>"#)
        } else {
            format!("<p:{node}{attrs}/>")
        }
    }
}

/// Touch only the noSelect attribute. Keep unrelated locks, connectors,
/// extension lists and namespace prefixes exactly where the producer put them.
pub(super) fn edit(n: Node, locked: bool) -> Result<(Range<usize>, String)> {
    let (props, name) = properties(n).context("对象缺少可写入的锁定属性")?;
    if let Some(node) = child(props, name) {
        if let Some(a) = node.attribute_node("noSelect") {
            return Ok((a.range_value(), if locked { "1" } else { "0" }.into()));
        }
        ensure!(locked, "缺少原始锁定标记");
        let at = node.range().start + opening(node).len();
        return Ok((at..at, r#" noSelect="1""#.to_owned()));
    }
    ensure!(locked, "缺少原始锁定标记");
    let ns = if props.lookup_namespace_uri(Some("a")) == Some(DRAWING) {
        String::new()
    } else {
        format!(r#" xmlns:a="{DRAWING}""#)
    };
    let lock = format!(r#"<a:{name}{ns} noSelect="1"/>"#);
    if raw(props).ends_with("/>") {
        Ok((props.range(), wrap(props, &lock)))
    } else {
        let at = match props.first_child() {
            Some(first) => first.range().start,
            None => props.range().start + raw(props).rfind("</").context("对象属性缺少结束标签")?,
        };
        Ok((at..at, lock))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_a_native_lock_preserves_other_flags_and_connector_endpoints() -> Result<()> {
        let patch = |source: &str, locked| -> Result<String> {
            let doc = Document::parse(source)?;
            let (range, replacement) = edit(doc.root_element(), locked)?;
            let mut output = source.to_owned();
            output.replace_range(range, &replacement);
            Document::parse(&output)?;
            Ok(output)
        };
        let source = format!(
            r#"<pic xmlns:d="{DRAWING}"><nvPicPr><cNvPicPr><d:picLocks noCrop="1" noGrp="1"/></cNvPicPr></nvPicPr></pic>"#
        );
        let locked = patch(&source, true)?;
        assert_eq!(locked, source.replace("1\"/>", "1\" noSelect=\"1\"/>"));
        let unlocked = patch(&locked, false)?;
        assert_eq!(unlocked, locked.replace("noSelect=\"1\"", "noSelect=\"0\""));
        let connector = r#"<cxnSp><nvCxnSpPr><cNvCxnSpPr><endCxn id="7" idx="3"/></cNvCxnSpPr></nvCxnSpPr></cxnSp>"#;
        let output = patch(connector, true)?;
        assert!(output.contains(&format!(
            r#"<a:cxnSpLocks xmlns:a="{DRAWING}" noSelect="1"/><endCxn id="7" idx="3"/>"#
        )));
        Ok(())
    }
}
