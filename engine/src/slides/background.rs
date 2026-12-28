//! A background belongs to p:cSld, never to the editable shape list. Restore
//! inheritance by removing the override, not by copying a master into a slide.
use super::*;

pub enum SlideBackground {
    Solid(u32),
    Image(Picture, PictureFit),
    Layout,
}

#[derive(Clone, Default)]
pub(super) enum Edit {
    #[default]
    Original,
    Solid,
    Image(Arc<Shape>),
    Layout(Option<Arc<Shape>>),
}

impl Slide {
    pub fn backdrop(&self) -> Option<&Shape> {
        match &self.background_edit {
            Edit::Original if self.source_background() == self.background => {
                self.scene.backdrop.as_ref()
            }
            Edit::Original | Edit::Solid => None,
            Edit::Image(shape) => Some(shape),
            Edit::Layout(shape) => shape.as_deref(),
        }
    }

    pub fn solid_background(&mut self, color: u32) {
        // Explicit white can cover an inherited white-based image or gradient.
        self.background = color & 0xffffff;
        self.background_edit = Edit::Solid;
    }

    pub(super) fn background_xml(
        &self,
        store: &mut impl FnMut(&Picture) -> Result<String>,
    ) -> Result<Option<String>> {
        let fill = match &self.background_edit {
            Edit::Original if self.source_background() == self.background => return Ok(None),
            Edit::Layout(_) => return Ok(Some(String::new())),
            Edit::Image(shape) => {
                let id = store(shape.image.as_ref().context("缺少背景图片")?)?;
                let crop = picture::region(shape.design.crop);
                format!(
                    r#"<a:blipFill><a:blip xmlns:r="{REL}" r:embed="{id}"/>{crop}<a:stretch><a:fillRect/></a:stretch></a:blipFill>"#
                )
            }
            Edit::Solid | Edit::Original => format!(
                r#"<a:solidFill><a:srgbClr val="{:06X}"/></a:solidFill>"#,
                self.background & 0xffffff,
            ),
        };
        Ok(Some(format!(
            "<p:bg><p:bgPr>{fill}<a:effectLst/></p:bgPr></p:bg>"
        )))
    }
}

impl Deck {
    pub fn set_background(&mut self, pages: &[usize], value: SlideBackground) -> Result<()> {
        ensure!(
            !pages.is_empty() && pages.iter().all(|&i| i < self.slides.len()),
            "所选幻灯片已变化"
        );
        match value {
            SlideBackground::Solid(color) => {
                for &i in pages {
                    self.slides[i].solid_background(color);
                }
            }
            SlideBackground::Image(image, fit) => {
                ensure!(
                    matches!(
                        image::guess_format(&image.bytes)?,
                        image::ImageFormat::Png | image::ImageFormat::Jpeg
                    ),
                    "背景图片支持 PNG 或 JPEG"
                );
                let mut shape = Shape::textbox(0., 0., self.width, self.height, "");
                shape.editable = false;
                shape.image = Some(image);
                shape.fit_picture(fit)?;
                Arc::make_mut(&mut shape.design).locked = true;
                let shape = Arc::new(shape);
                for &i in pages {
                    let slide = &mut self.slides[i];
                    slide.background = 0xffffff;
                    slide.background_edit = Edit::Image(shape.clone());
                }
            }
            SlideBackground::Layout => {
                // Resolve each distinct layout only once and finish all fallible
                // work before changing any page, including reused slide masters.
                let mut layouts = HashMap::new();
                for &i in pages {
                    let path = self.slides[i].scene.layout.clone();
                    if let std::collections::hash_map::Entry::Vacant(entry) = layouts.entry(path) {
                        let blank = self.blank_after(i)?;
                        entry.insert(blank.backdrop().cloned().map(Arc::new));
                    }
                }
                for &i in pages {
                    let slide = &mut self.slides[i];
                    let shape = layouts[&slide.scene.layout].clone();
                    slide.background = shape.as_ref().and_then(|s| s.fill).unwrap_or(0xffffff);
                    slide.background_edit = Edit::Layout(shape);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_native_background_roundtrip_restores_master_without_touching_foreground() -> Result<()>
    {
        let pkg = Package::new(include_bytes!("../../assets/blank.pptx").to_vec())?;
        let master = "ppt/slideMasters/slideMaster1.xml";
        let mut changes = Changes::new();
        changes.insert(
            master.into(),
            pkg.xml(master)?
                .replace(
                    r#"<p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef>"#,
                    r#"<p:bgPr><a:solidFill><a:srgbClr val="345678"/></a:solidFill></p:bgPr>"#,
                )
                .into_bytes(),
        );
        let mut deck = Deck::read(Package::new(pkg.save(changes)?)?)?;
        deck.slides.push(deck.slides[0].duplicate());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(32, 70).write_to(&mut png, image::ImageFormat::Png)?;
        let photo = Picture::from_bytes(png.into_inner())?;
        deck.slides[0]
            .shapes
            .push(Shape::image(photo.clone(), deck.width, deck.height));
        let items = deck.slides[0].shapes.len();
        let fill = SlideBackground::Image(photo.clone(), PictureFit::Fill);
        deck.set_background(&[0, 1], fill)?;
        let pkg = Package::new(deck.bytes()?)?;
        assert_eq!(
            pkg.part_names()
                .filter(|p| p.starts_with("ppt/media/qbp"))
                .count(),
            1
        );
        let mut deck = Deck::read(pkg)?;
        for page in &deck.slides[..2] {
            let shape = page.backdrop().unwrap();
            assert_eq!(shape.image.as_ref().unwrap().bytes, photo.bytes);
            assert!(shape.design.crop[1] > 0.);
        }
        assert!(
            deck.set_background(&[0, deck.slides.len()], SlideBackground::Solid(0))
                .is_err()
        );
        assert!(deck.slides[0].backdrop().unwrap().image.is_some());
        let source = deck.slides[0].shapes.last().unwrap().image.clone().unwrap();
        deck.set_background(&[0, 1], SlideBackground::Image(source, PictureFit::Reset))?;
        let pkg = Package::new(deck.bytes()?)?;
        assert_eq!(
            pkg.part_names()
                .filter(|p| p.starts_with("ppt/media/qbp"))
                .count(),
            1
        );
        deck.set_background(&[0], SlideBackground::Solid(0xffffff))?;
        deck.set_background(&[1], SlideBackground::Layout)?;
        assert_eq!(deck.slides[1].background, 0x345678);
        let deck = Deck::read(Package::new(deck.bytes()?)?)?;
        assert_eq!(deck.slides[1].background, 0x345678);
        assert_eq!(deck.slides[0].background, 0xffffff);
        assert!(deck.slides[0].backdrop().is_none_or(|s| s.image.is_none()));
        assert_eq!(deck.slides[0].shapes.len(), items);
        assert_eq!(
            deck.slides[0]
                .shapes
                .last()
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .bytes,
            photo.bytes
        );
        Ok(())
    }
}
