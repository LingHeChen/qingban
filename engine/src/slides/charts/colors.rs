//! Native chart palette parts. Editing the colors of a shared or duplicated
//! chart never mutates another object's theme or its workbook.
use super::*;
use crate::office::drawingml::Store;
const RELATION: &str = "http://schemas.microsoft.com/office/2011/relationships/chartColorStyle";
const STYLE: &str = "http://schemas.microsoft.com/office/drawing/2012/chartStyle";
fn part((pkg, owner): (&Package, &str), theme: &Theme) -> Option<Vec<u32>> {
    let refs = pkg.xml(&rel_path(owner)).ok()?;
    let doc = Document::parse(&refs).ok()?;
    let r = doc.root_element().children().find(|n| {
        attr(*n, "Type") == Some(RELATION) && attr(*n, "TargetMode") != Some("External")
    })?;
    let path = relative(owner, attr(r, "Target")?);
    let xml = pkg.xml(&path).ok()?;
    let doc = Document::parse(&xml).ok()?;
    let root = doc.root_element();
    if !tag(root, "colorStyle") || root.tag_name().namespace() != Some(STYLE) {
        return None;
    }
    let mut base: Vec<_> = root
        .children()
        .filter(Node::is_element)
        .filter_map(|n| theme.resolve(n, None).map(|s| s.color))
        .take(8)
        .collect();
    if base.is_empty() {
        return None;
    }
    let n = base.len();
    for var in root
        .children()
        .filter(|n| tag(*n, "variation"))
        .skip(1)
        .take(7)
    {
        for i in 0..n {
            if base.len() == 8 {
                return Some(base);
            }
            base.push(theme::modify(var, base[i]).color);
        }
    }
    Some(base)
}
pub fn read(owner: Option<(&Package, &str)>, theme: &Theme) -> [u32; 8] {
    let custom = owner.and_then(|p| part(p, theme));
    std::array::from_fn(|i| {
        if let Some(v) = &custom {
            return v[i % v.len()];
        }
        theme
            .value(&format!("accent{}", i % 6 + 1))
            .unwrap_or(COLORS[i])
    })
}
pub fn write(store: &mut Store, name: &str, refs: &mut String, colors: [u32; 8]) -> Result<()> {
    let doc = Document::parse(refs)?;
    let mut id = "rIdQBColors".to_owned();
    let mut original = None;
    if let Some(r) = doc
        .root_element()
        .children()
        .find(|n| attr(*n, "Type") == Some(RELATION))
    {
        if let Some(target) =
            attr(r, "Target").filter(|_| attr(r, "TargetMode") != Some("External"))
        {
            let p = relative(name, target);
            if p.starts_with(&format!("{}/charts/QbColors", store.root()))
                && store.unique(&p)
                && store.unique(name)
                && !store.changes.contains_key(&p)
            {
                original = Some(p)
            }
        }
        *refs = patch(refs, vec![(r.range(), String::new())])?;
    }
    let path = match original {
        Some(p) => p,
        None => store.part(
            "charts/QbColors",
            "xml",
            "application/vnd.ms-office.chartcolorstyle+xml",
        )?,
    };
    while refs.contains(&id) {
        id.push('x')
    }
    let mut xml = format!(
        r#"<cs:colorStyle xmlns:cs="{STYLE}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" meth="cycle" id="10">"#
    );
    for color in colors {
        xml.push_str(&format!(r#"<a:srgbClr val="{:06X}"/>"#, color & 0xffffff));
    }
    xml.push_str("<cs:variation/></cs:colorStyle>");
    store.changes.insert(path.clone(), xml.into_bytes());
    let target = drawingml::target(name, &path);
    *refs = append_xml(
        refs,
        &format!(
            r#"<Relationship Id="{id}" Type="{RELATION}" Target="{}"/>"#,
            esc(&target)
        ),
    )?;
    Ok(())
}
