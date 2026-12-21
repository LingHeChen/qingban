//! PPTX media metadata. Package resources stay lazy until the user presses play.
use super::*;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Audio,
    Video,
}
impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Audio => "音频",
            Self::Video => "视频",
        }
    }
    fn relationship(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }
}
#[derive(Clone, Debug)]
pub enum MediaSource {
    Embedded(String),
    External(String),
    Missing,
    Inserted { bytes: Arc<[u8]>, extension: String },
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaStart {
    #[default]
    OnClick,
    Automatic,
    OnPageClick,
}
impl MediaStart {
    pub fn label(self) -> &'static str {
        match self {
            Self::OnClick => "点击媒体后播放",
            Self::Automatic => "进入本页直接播放",
            Self::OnPageClick => "下一次点击页面播放",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaybackSettings {
    pub start: MediaStart,
    pub looping: bool,
}
#[derive(Clone, Debug)]
pub struct Media {
    pub kind: MediaKind,
    pub source: MediaSource,
    pub name: String,
    pub playback: PlaybackSettings,
}
impl Media {
    pub fn from_path(path: &Path) -> Result<Self> {
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kind = match extension.as_str() {
            "mp4" | "mov" | "m4v" | "wmv" | "avi" => MediaKind::Video,
            "mp3" | "m4a" | "aac" | "wav" | "wma" => MediaKind::Audio,
            _ => bail!(
                "支持插入 MP4、MOV、M4V、MP3、M4A、AAC、WAV；旧 WMV/WMA/AVI 可保留但不保证播放"
            ),
        };
        let file = std::fs::File::open(path)?;
        ensure!(
            file.metadata()?.len() <= 256 * 1024 * 1024,
            "插入媒体超过 256 MiB 限制"
        );
        let mut bytes = vec![];
        file.take(256 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            !bytes.is_empty() && bytes.len() <= 256 * 1024 * 1024,
            "媒体为空或过大"
        );
        Ok(Self {
            kind,
            source: MediaSource::Inserted {
                bytes: bytes.into(),
                extension,
            },
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            playback: PlaybackSettings::default(),
        })
    }
    pub fn description(&self) -> String {
        match &self.source {
            MediaSource::External(_) => format!("{} · 外部链接（不会自动访问）", self.kind.label()),
            MediaSource::Missing => format!("{} · 资源关系缺失", self.kind.label()),
            _ => format!("{} · {}", self.kind.label(), self.name),
        }
    }
    fn content_type(&self, extension: &str) -> &'static str {
        match extension {
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "aac" => "audio/aac",
            "wav" => "audio/wav",
            "mov" => "video/quicktime",
            "wma" => "audio/x-ms-wma",
            "wmv" => "video/x-ms-wmv",
            "avi" => "video/x-msvideo",
            _ => "video/mp4",
        }
    }
}

pub(super) fn read_media(pkg: &Package, part: &str, n: Node) -> Option<Media> {
    let marker = n
        .descendants()
        .find(|v| tag(*v, "media") && attr(*v, "embed").is_some())
        .or_else(|| {
            n.descendants().find(|v| {
                matches!(
                    v.tag_name().name(),
                    "videoFile" | "audioFile" | "wavAudioFile"
                )
            })
        })?;
    let kind = if desc(n, "videoFile").is_some() {
        MediaKind::Video
    } else if desc(n, "audioFile").is_some() || desc(n, "wavAudioFile").is_some() {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };
    let id = attr(marker, "embed").or_else(|| attr(marker, "link"));
    let mut source = MediaSource::Missing;
    if let (Some(id), Ok(xml)) = (id, pkg.xml(&rel_path(part)))
        && let Ok(doc) = Document::parse(&xml)
        && let Some(r) = doc
            .root_element()
            .children()
            .find(|v| attr(*v, "Id") == Some(id))
        && let Some(target) = attr(r, "Target")
    {
        source = if attr(r, "TargetMode") == Some("External") {
            MediaSource::External(target.into())
        } else {
            MediaSource::Embedded(relative(part, target))
        };
    }
    // Some producers only write p14:media; infer its kind from the resource suffix.
    let kind = if desc(n, "videoFile").is_none() && desc(n, "audioFile").is_none() {
        match &source {
            MediaSource::Embedded(p) | MediaSource::External(p)
                if matches!(
                    p.rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "mp3" | "m4a" | "aac" | "wav" | "wma"
                ) =>
            {
                MediaKind::Audio
            }
            _ => kind,
        }
    } else {
        kind
    };
    Some(Media {
        kind,
        source,
        name: desc(n, "cNvPr")
            .and_then(|v| attr(v, "name"))
            .unwrap_or(kind.label())
            .into(),
        playback: super::playback::read(n),
    })
}
impl Deck {
    /// Extract only package media, into an owned private temporary file. Never dereference external links.
    pub fn media_file(&self, media: &Media) -> Result<tempfile::NamedTempFile> {
        let mut file = tempfile::Builder::new()
            .prefix("qingban-media-")
            .tempfile()?;
        match &media.source {
            MediaSource::Embedded(path) => {
                ensure!(
                    path.starts_with("ppt/")
                        && !path.split('/').any(|p| p == ".." || p.is_empty())
                        && !path.contains('\\')
                        && !path.contains('\0'),
                    "非法媒体资源路径"
                );
                let mut archive = self.pkg.archive();
                let member = archive.by_name(path).context("媒体资源不存在")?;
                ensure!(
                    member.size() <= 512 * 1024 * 1024,
                    "嵌入媒体超过 512 MiB 播放限制"
                );
                let copied = std::io::copy(&mut member.take(512 * 1024 * 1024 + 1), &mut file)?;
                ensure!(copied > 0 && copied <= 512 * 1024 * 1024, "媒体为空或过大");
            }
            MediaSource::Inserted { bytes, .. } => file.write_all(bytes)?,
            MediaSource::External(_) => bail!("外链媒体不会自动访问；请先下载可信文件后重新插入"),
            MediaSource::Missing => bail!("媒体资源关系缺失"),
        }
        file.flush()?;
        Ok(file)
    }
    pub fn insert_media(&mut self, slide: usize, path: &Path) -> Result<usize> {
        ensure!(slide < self.slides.len(), "幻灯片不存在");
        let media = Media::from_path(path)?;
        let mut shape = Shape::textbox(
            self.width * 0.2,
            self.height * 0.2,
            self.width * 0.6,
            self.height * 0.6,
            "",
        );
        if media.kind == MediaKind::Audio {
            shape.w = self.width * 0.3;
            shape.h = self.height * 0.15;
        }
        shape.editable = false;
        // A standard PNG poster keeps the new media object visible in Office and static exports.
        let mut poster = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            320,
            180,
            image::Rgba([40, 66, 60, 255]),
        ))
        .write_to(&mut poster, image::ImageFormat::Png)?;
        shape.image = Some(Picture::from_bytes(poster.into_inner())?);
        shape.media = Some(media);
        let objects = &mut self.slides[slide].shapes;
        objects.push(shape);
        Ok(objects.len() - 1)
    }
}
pub(super) fn store_media(
    media: &Media,
    count: &mut usize,
    types: &mut String,
    refs: &mut String,
    changes: &mut Changes,
) -> Result<(String, String)> {
    let MediaSource::Inserted { bytes, extension } = &media.source else {
        bail!("只能序列化新插入的媒体")
    };
    *count += 1;
    while types.contains(&format!("media/qbm{count}.")) || refs.contains(&format!("rIdQBM{count}"))
    {
        *count += 1;
    }
    let name = format!("media/qbm{count}.{extension}");
    let id = format!("rIdQBM{count}");
    let legacy = format!("{id}Legacy");
    add_type(types, &format!("ppt/{name}"), media.content_type(extension))?;
    add_rel(
        refs,
        &legacy,
        media.kind.relationship(),
        &format!("../{name}"),
    )?;
    *refs = append_xml(
        refs,
        &format!(
            r#"<Relationship Id="{id}" Type="http://schemas.microsoft.com/office/2007/relationships/media" Target="../{name}"/>"#
        ),
    )?;
    changes.insert(format!("ppt/{name}"), bytes.to_vec());
    Ok((id, legacy))
}
pub(super) fn media_xml(
    media: &Media,
    next: u64,
    pr: &str,
    ids: &(String, String),
    poster: Option<&str>,
) -> String {
    let blip = poster.map_or_else(
        || "<a:blip/>".to_owned(),
        |id| format!(r#"<a:blip r:embed="{id}"/>"#),
    );
    let (id, legacy) = ids;
    let kind = match media.kind {
        MediaKind::Audio => "audioFile",
        MediaKind::Video => "videoFile",
    };
    format!(
        r#"<p:pic xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p:nvPicPr><p:cNvPr id="{next}" name="{}"><a:hlinkClick r:id="" action="ppaction://media"/></p:cNvPr><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr><a:{kind} r:link="{legacy}"/><p:extLst><p:ext uri="{{DAA4B4D4-5D71-4841-9C94-3DE7FCFB603D}}"><p14:media r:embed="{id}"/></p:ext></p:extLst></p:nvPr></p:nvPicPr><p:blipFill>{blip}<a:stretch><a:fillRect/></a:stretch></p:blipFill>{pr}</p:pic>"#,
        esc(&media.name)
    )
}
