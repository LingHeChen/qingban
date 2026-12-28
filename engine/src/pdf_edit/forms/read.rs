use super::*;

pub(super) fn item<'a>(
    doc: &'a Document,
    d: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Object>> {
    Ok(if d.has(key) {
        Some(d.get_deref(key, doc)?)
    } else {
        None
    })
}

fn text(o: &Object) -> Result<String> {
    ensure!(o.as_str()?.len() <= MAX_TEXT * 4 + 2, "字段过长");
    Ok(lopdf::decode_text_string(o)?
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

fn refs(doc: &Document, d: &Dictionary, key: &[u8]) -> Result<Vec<ObjectId>> {
    let Some(value) = item(doc, d, key)? else {
        return Ok(Vec::new());
    };
    let raw = value.as_array()?;
    ensure!(raw.len() <= MAX_FIELDS, "表单字段过多");
    raw.iter().map(|o| Ok(o.as_reference()?)).collect()
}

pub(super) fn check_passive(doc: &Document, form: &Dictionary) -> Result<()> {
    let catalog = doc.catalog()?;
    ensure!(!form.has(b"XFA"), "XFA 动态表单仅支持查看");
    ensure!(
        item(doc, form, b"SigFlags")?
            .map(Object::as_i64)
            .transpose()?
            .unwrap_or(0)
            == 0,
        "此表单含签名保护"
    );
    ensure!(
        item(doc, form, b"CO")?
            .map(Object::as_array)
            .transpose()?
            .is_none_or(|a| a.is_empty()),
        "自动计算表单仅支持查看"
    );
    ensure!(
        !catalog.has(b"AA")
            && !item(doc, catalog, b"Names")?
                .is_some_and(|o| o.as_dict().is_ok_and(|n| n.has(b"JavaScript"))),
        "含自动动作的 PDF 不支持填写"
    );
    // Direct dictionaries can occur in OpenAction, Names and chained
    // actions. References themselves are scanned once via doc.objects.
    fn passive(doc: &Document, object: &Object, depth: usize) -> Result<()> {
        ensure!(depth <= 64, "表单结构过深，已保留原稿");
        let d = match object {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            Object::Array(a) => {
                for value in a {
                    passive(doc, value, depth + 1)?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        ensure!(
            !d.has(b"JS")
                && !d.has(b"AA")
                && !(d.has(b"ByteRange") && d.has(b"Contents"))
                && !matches!(
                    item(doc, d, b"S")?.and_then(|o| o.as_name().ok()),
                    Some(b"JavaScript" | b"Launch" | b"SubmitForm" | b"ImportData" | b"ResetForm")
                ),
            "含脚本、提交或自动动作的表单仅支持查看"
        );
        for (_, value) in d.iter() {
            passive(doc, value, depth + 1)?;
        }
        Ok(())
    }
    for object in doc.objects.values() {
        passive(doc, object, 0)?;
    }
    Ok(())
}

struct Reader<'a> {
    doc: &'a Document,
    form: &'a Dictionary,
    positions: HashMap<ObjectId, (usize, ObjectId, Space)>,
    names: HashSet<String>,
    count: usize,
    fields: Fields,
}

impl Reader<'_> {
    fn widget(&self, id: ObjectId) -> Result<FormWidget> {
        let (page, pid, space) = self.positions.get(&id).copied().context("控件未关联页面")?;
        let d = self.doc.get_dictionary(id)?;
        ensure!(
            !d.has(b"A") && !d.has(b"AA") && !d.has(b"OC"),
            "交互控件只读"
        );
        if let Ok(p) = d.get(b"P") {
            ensure!(p.as_reference()? == pid, "控件目标页异常");
        }
        let flags = item(self.doc, d, b"F")?
            .map(Object::as_i64)
            .transpose()?
            .unwrap_or(0);
        ensure!(
            flags & (1 | 2 | 8 | 16 | 32 | 64 | 128 | 256 | 512) == 0,
            "表单控件已锁定或隐藏"
        );
        if let Some(mk) = item(self.doc, d, b"MK")? {
            ensure!(
                item(self.doc, mk.as_dict()?, b"R")?
                    .map(Object::as_i64)
                    .transpose()?
                    .unwrap_or(0)
                    == 0,
                "不支持单独旋转的控件"
            );
        }
        let a = d.get_deref(b"Rect", self.doc)?.as_array()?;
        ensure!(a.len() == 4, "字段坐标无效");
        let [l, b, r, t] = [
            a[0].as_float()?,
            a[1].as_float()?,
            a[2].as_float()?,
            a[3].as_float()?,
        ];
        ensure!([l, b, r, t].iter().all(|v| v.is_finite()), "字段坐标无效");
        let [x1, y1] = space.to_view([l, b]);
        let [x2, y2] = space.to_view([r, t]);
        let [width, height] = space.size();
        ensure!(
            x1.min(x2) >= -0.5
                && y1.min(y2) >= -0.5
                && x1.max(x2) <= width + 0.5
                && y1.max(y2) <= height + 0.5
                && (r - l).abs() > 2.
                && (t - b).abs() > 2.,
            "字段超出页面"
        );
        Ok(FormWidget {
            page,
            id,
            rect: [x1.min(x2), y1.min(y2), (x1 - x2).abs(), (y1 - y2).abs()],
            size: [(r - l).abs(), (t - b).abs()],
            option: 0,
            field: self.fields.fields.len(),
        })
    }

    fn terminal(
        &self,
        id: ObjectId,
        parents: &[ObjectId],
        ids: &[ObjectId],
    ) -> Result<(FormField, Vec<FormWidget>)> {
        let doc = self.doc;
        let field = doc.get_dictionary(id)?;
        let inherit = |key: &[u8]| -> Result<Option<&Object>> {
            for parent in parents.iter().rev() {
                if let Some(value) = item(doc, doc.get_dictionary(*parent)?, key)? {
                    return Ok(Some(value));
                }
            }
            item(doc, self.form, key)
        };
        let flags = inherit(b"Ff")?
            .map(Object::as_i64)
            .transpose()?
            .unwrap_or(0);
        ensure!(
            flags >= 0 && flags & 1 == 0 && !field.has(b"A") && !field.has(b"AA"),
            "只读控件"
        );
        let mut parts = Vec::new();
        for p in parents {
            let d = doc.get_dictionary(*p)?;
            if let Some(s) = item(doc, d, b"T")? {
                parts.push(text(s)?);
            }
        }
        let name = parts.join(".");
        ensure!(
            !name.trim().is_empty() && name.len() <= 4096,
            "字段名称异常"
        );
        let mut widgets: Vec<_> = ids
            .iter()
            .map(|&id| self.widget(id))
            .collect::<Result<_>>()?;
        let ft = inherit(b"FT")?.context("未指定字段类型")?.as_name()?;
        let v = inherit(b"V")?.filter(|v| !matches!(v, Object::Null));
        let mut exports = Vec::new();
        let mut style = appearance::Style::default();
        let (kind, value) = match ft {
            b"Tx" | b"Ch" => {
                style = appearance::style(inherit(b"DA")?, inherit(b"Q")?)?;
                for w in &widgets {
                    appearance::check(doc, w)?;
                }
                let current = v.map(text).transpose()?.unwrap_or_default();
                if ft == b"Tx" {
                    ensure!(
                        flags & ((1 << 13) | (1 << 20) | (1 << 24) | (1 << 25)) == 0
                            && !field.has(b"RV"),
                        "不支持密码、文件、梳状或富文本字段"
                    );
                    let multiline = flags & (1 << 12) != 0;
                    let limit = inherit(b"MaxLen")?
                        .map(Object::as_i64)
                        .transpose()?
                        .unwrap_or(MAX_TEXT as i64);
                    ensure!(limit > 0 && current.len() <= MAX_TEXT * 4, "字段长度异常");
                    (
                        FormKind::Text {
                            multiline,
                            max_len: (limit as usize).min(MAX_TEXT),
                        },
                        FormValue::Text(current),
                    )
                } else {
                    ensure!(
                        flags & (1 << 17) != 0 && flags & ((1 << 18) | (1 << 21)) == 0,
                        "仅支持单选下拉框"
                    );
                    let list = inherit(b"Opt")?.context("缺少选项")?.as_array()?;
                    ensure!(!list.is_empty() && list.len() <= 1000, "选项过多或为空");
                    let mut options = Vec::new();
                    let mut seen = HashSet::new();
                    for raw in list {
                        let (export, label) = match doc.dereference(raw)?.1 {
                            Object::Array(pair) if pair.len() == 2 => {
                                (text(&pair[0])?, text(&pair[1])?)
                            }
                            o => {
                                let s = text(o)?;
                                (s.clone(), s)
                            }
                        };
                        ensure!(
                            seen.insert(export.clone())
                                && !label.trim().is_empty()
                                && label.len() <= 4096,
                            "下拉框选项无效"
                        );
                        options.push(label);
                        exports.push(export.into_bytes());
                    }
                    let index = exports.iter().position(|s| s == current.as_bytes());
                    ensure!(current.is_empty() || index.is_some(), "下拉框当前值无效");
                    (FormKind::Dropdown(options), FormValue::Selected(index))
                }
            }
            b"Btn" => {
                ensure!(flags & (1 << 16) == 0, "按钮不能填写");
                let radio = flags & (1 << 15) != 0;
                let mut selected = None;
                for w in &mut widgets {
                    let d = doc.get_dictionary(w.id)?;
                    let ap = d
                        .get_deref(b"AP", doc)?
                        .as_dict()?
                        .get_deref(b"N", doc)?
                        .as_dict()?;
                    ensure!(ap.len() == 2 && ap.has(b"Off"), "按钮外观复杂");
                    ap.get_deref(b"Off", doc)?.as_stream()?;
                    let on = ap
                        .iter()
                        .find(|(name, _)| name.as_slice() != b"Off")
                        .context("缺少选中外观")?
                        .0
                        .to_owned();
                    ap.get_deref(&on, doc)?.as_stream()?;
                    w.option = if let Some(index) = exports.iter().position(|s| s == &on) {
                        index
                    } else {
                        exports.push(on.clone());
                        exports.len() - 1
                    };
                    if let Some(as_) = item(doc, d, b"AS")? {
                        let state = as_.as_name()?;
                        ensure!(state == on || state == b"Off", "未知勾选状态");
                        if state == on {
                            ensure!(selected.is_none_or(|n| n == w.option), "按钮组存在多个值");
                            selected = Some(w.option);
                        }
                    }
                }
                ensure!(radio || exports.len() == 1, "复选框外观不一致");
                if let Some(v) = v {
                    let name = v.as_name()?;
                    let at = exports.iter().position(|s| s == name);
                    ensure!(name == b"Off" || at.is_some(), "未知选中值");
                    ensure!(selected.is_none() || selected == at, "外观与字段值不符");
                    selected = at;
                }
                (
                    if radio {
                        FormKind::Radio
                    } else {
                        FormKind::Check
                    },
                    FormValue::Selected(selected),
                )
            }
            _ => bail!("不支持此字段类型"),
        };
        Ok((
            FormField {
                name,
                id,
                required: flags & 2 != 0,
                kind,
                value,
                exports,
                style,
            },
            widgets,
        ))
    }

    fn visit(&mut self, id: ObjectId, parents: &mut Vec<ObjectId>) -> Result<()> {
        ensure!(
            parents.len() < 48
                && self.fields.nodes.insert(id)
                && self.fields.nodes.len() <= MAX_FIELDS,
            "字段树过深、重复或损坏"
        );
        let d = self.doc.get_dictionary(id)?;
        ensure!(
            d.get(b"Parent")
                .ok()
                .map(Object::as_reference)
                .transpose()?
                == parents.last().copied(),
            "字段父级异常"
        );
        let children = refs(self.doc, d, b"Kids")?;
        parents.push(id);
        let mut ids = Vec::new();
        let mut branches = Vec::new();
        if children.is_empty() && self.positions.contains_key(&id) {
            ids.push(id);
        }
        for kid in children {
            let k = self.doc.get_dictionary(kid)?;
            if self.positions.contains_key(&kid) && !k.has(b"T") && !k.has(b"FT") {
                ensure!(
                    k.get(b"Parent")?.as_reference()? == id
                        && self.fields.nodes.insert(kid)
                        && self.fields.nodes.len() <= MAX_FIELDS,
                    "控件父级或引用无效"
                );
                ids.push(kid);
            } else {
                branches.push(kid);
            }
        }
        ensure!(
            ids.is_empty() || branches.is_empty(),
            "混合字段层级，已保留原件"
        );
        if branches.is_empty() {
            match self.terminal(id, parents, &ids) {
                Ok((field, widgets)) if !widgets.is_empty() => {
                    self.count += field.name.len()
                        + match &field.value {
                            FormValue::Text(s) => s.len(),
                            _ => 0,
                        };
                    ensure!(
                        self.count <= 8 * 1024 * 1024 && self.names.insert(field.name.clone()),
                        "字段名称重复或内容过多"
                    );
                    self.fields.fields.push(field);
                    self.fields.widgets.extend(widgets);
                }
                _ => self.fields.skipped += 1,
            }
        } else {
            for kid in branches {
                self.visit(kid, parents)?;
            }
        }
        parents.pop();
        Ok(())
    }
}

pub(super) fn inspect(doc: &Document, pages: &[(usize, i32)]) -> Result<Fields> {
    let form = doc
        .catalog()?
        .get_deref(b"AcroForm", doc)
        .context("此 PDF 没有交互表单")?
        .as_dict()?;
    check_passive(doc, form)?;
    let ids = doc.page_iter().take(pages.len() + 1).collect::<Vec<_>>();
    ensure!(ids.len() == pages.len(), "表单页数不一致");
    let mut positions = HashMap::new();
    for (page, &(ordinal, turns)) in pages.iter().enumerate() {
        let pid = ids[ordinal];
        let d = doc.get_dictionary(pid)?;
        let Some(annots) = item(doc, d, b"Annots")? else {
            continue;
        };
        let mut space = None;
        for raw in annots.as_array()? {
            let (id, o) = doc.dereference(raw)?;
            let a = o.as_dict()?;
            if matches!(a.get(b"Subtype").and_then(Object::as_name), Ok(b"Widget")) {
                if space.is_none() {
                    space = Some(Space::read(doc, pid, turns)?);
                }
                ensure!(
                    positions
                        .insert(id.context("直接控件只可查看")?, (page, pid, space.unwrap()))
                        .is_none()
                        && positions.len() <= MAX_FIELDS,
                    "重复控件或数量超限"
                );
            }
        }
    }
    let mut scan = Reader {
        doc,
        form,
        positions,
        names: HashSet::new(),
        count: 0,
        fields: Fields::default(),
    };
    for id in refs(doc, form, b"Fields")? {
        scan.visit(id, &mut vec![])?;
    }
    ensure!(
        scan.positions
            .keys()
            .all(|id| scan.fields.nodes.contains(id)),
        "存在未关联字段的表单控件"
    );
    scan.fields.widgets.sort_by(|a, b| {
        a.page
            .cmp(&b.page)
            .then_with(|| a.rect[1].total_cmp(&b.rect[1]))
            .then_with(|| a.rect[0].total_cmp(&b.rect[0]))
    });
    Ok(scan.fields)
}
