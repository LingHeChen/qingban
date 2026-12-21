//! Inspect local PPTX fixtures. No external resources are opened and no
//! note text, presentation text or source paths are included in the report.
use anyhow::{Result, ensure};
use qingban_engine::office::{Package, slides::*};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

fn object(s: &Shape) -> Value {
    let q = &s.design;
    json!({"id":s.shape_id(),"rect":[s.x,s.y,s.w,s.h],"fill":s.fill,"visible":!q.hidden,
        "size":s.style.size,"text_color":s.style.color,"bold":s.style.bold,
        "placeholder":q.placeholder,"picture":s.image.is_some(),"crop":q.crop,
        "rotation":q.rotation,"group":q.group.as_ref().map(|g|g.objects.len()),
        "jump":match &q.jump {Some(Jump::Part(part))=>Some(part),_=>None},
        "paragraphs":q.text.as_ref().map(|r|r.paragraphs.len()),"editable":s.editable})
}
fn inspect(p: &Path) -> Result<Value> {
    let bytes = std::fs::read(p)?;
    let deck = Deck::read(Package::new(bytes.clone())?)?;
    let original = deck.bytes()?;
    ensure!(original == bytes, "未编辑时文件字节发生变化");
    let mut moved = 0usize;
    if let Some(root) = std::env::var_os("QINGBAN_PPTX_REPORTS") {
        let root = Path::new(&root);
        std::fs::create_dir_all(root.join("pdf"))?;
        std::fs::create_dir_all(root.join("moved"))?;
        let name = p.file_name().unwrap();
        let pdf = qingban_engine::export::pdf(&qingban_engine::Body::Slides(deck.clone()))?;
        std::fs::write(root.join("pdf").join(name).with_extension("pdf"), pdf)?;
        let mut changed = deck.clone();
        for slide in &mut changed.slides {
            for object in &mut slide.shapes {
                if object.design.locked || object.design.hidden {
                    continue;
                }
                object.x += 3.25;
                object.y -= 1.75;
                moved += 1;
            }
        }
        let out = changed.bytes()?;
        let path = root.join("moved").join(name);
        ensure!(
            p.canonicalize()? != path.canonicalize().unwrap_or_else(|_| path.clone()),
            "禁止覆盖源文件"
        );
        std::fs::write(path, &out)?;
        let check = Deck::read(Package::new(out)?)?;
        ensure!(changed.slides.len() == check.slides.len(), "页数不一致");
        for (index, (a, b)) in changed.slides.iter().zip(check.slides.iter()).enumerate() {
            ensure!(
                a.notes() == b.notes()
                    && a.scene.animation.clicks() == b.scene.animation.clicks()
                    && a.scene.transition.kind == b.scene.transition.kind
                    && a.shapes.len() == b.shapes.len(),
                "第 {} 页的备注、动画、切换或对象数量改变",
                index + 1
            );
            for (x, y) in a.shapes.iter().zip(&b.shapes) {
                ensure!(
                    (x.x - y.x).abs() < 0.01
                        && (x.y - y.y).abs() < 0.01
                        && (x.w - y.w).abs() < 0.01
                        && (x.h - y.h).abs() < 0.01
                        && x.text == y.text
                        && x.shape_id() == y.shape_id(),
                    "第 {} 页对象 {} 的位置、尺寸或文本不匹配",
                    index + 1,
                    x.shape_id()
                );
            }
        }
    }
    let mut pages = vec![];
    for slide in &deck.slides {
        let scene = &slide.scene;
        let transition = &scene.transition;
        let anim = &scene.animation;
        let clicks = anim
            .steps
            .iter()
            .map(|s| {
                s.effects.iter().map(|e|
            json!({"id":e.target,"phase":format!("{:?}",e.phase),"start":e.delay,"end":e.end(),
                "kind":format!("{:?}",e.change).split(['(',' ','{']).next().unwrap_or_default()})
        ).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        pages.push(json!({"master":scene.master,"layout":scene.layout,"theme":scene.theme,
            "background":slide.background,"backdrop":slide.backdrop().map(object),"hidden":scene.hidden,
            "underlay":scene.underlay.iter().map(object).collect::<Vec<_>>(),
            "posters":scene.posters.iter().map(object).collect::<Vec<_>>(),
            "shapes":slide.shapes.iter().map(object).collect::<Vec<_>>(),"clicks":clicks,
            "notes":!slide.notes().is_empty(),"unsupported":scene.unsupported,
            "transition":format!("{:?}",transition.kind),"fallback":transition.substitute,
            "duration":transition.duration,"after":transition.after,"on_click":transition.on_click,
        }));
    }
    Ok(json!({"size":[deck.width,deck.height],"pages":pages,"moved":moved}))
}
fn main() -> Result<()> {
    let mut reports = BTreeMap::new();
    for name in std::env::args_os().skip(1) {
        let path = Path::new(&name);
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let result = inspect(path).unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
        reports.insert(file, result);
    }
    ensure!(!reports.is_empty(), "请指定一个或多个 PPTX 文件");
    println!("{}", serde_json::to_string(&reports)?);
    Ok(())
}
