//! Built-in style IDs for decks which omit the corresponding tableStyles
//! definitions. Explicit XML overrides these defaults, including noFill.
//! Identifiers follow the Office table style gallery. Each family has
//! accent variants plus a neutral variant where one is defined.
use super::*;
use crate::office::slides::theme::tint;
use Family::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Plain,
    Grid,
    Theme1,
    Theme2,
    Light1,
    Light2,
    Light3,
    Medium1,
    Medium2,
    Medium3,
    Medium4,
    Dark1,
    Dark2,
}

const STYLES: &[(u128, Family, usize)] = &[
    (0x2d5abb2605874c30899992f81fd0307c, Plain, 0),
    (0x3c2ffa5d87b4456a98211d502468cf0f, Theme1, 1),
    (0x284e427a3d554303bf806455036e1de7, Theme1, 2),
    (0x69c7853c536d4a76a0aedd22124d55a5, Theme1, 3),
    (0x775dcb029bb847fd890785c794f793ba, Theme1, 4),
    (0x35758fb79ac545528a53c91805e547fa, Theme1, 5),
    (0x08fb837dc8274efaa0574d05807e0f7c, Theme1, 6),
    (0x5940675ab579460e94d154222c63f5da, Grid, 0),
    (0xd113a9d29d6b4929aa2df23b5ee8cbe7, Theme2, 1),
    (0x18603fdce32a4ab5989c0864c3ead2b8, Theme2, 2),
    (0x306799f8075e4a3aa7f67fbc6576f1a4, Theme2, 3),
    (0xe269d01ebc324049b4635c60d7b0ccd2, Theme2, 4),
    (0x327f97bbc8334fb7bde53f7075034690, Theme2, 5),
    (0x638b18551b754fbe930c398ba8c253c6, Theme2, 6),
    (0x9d7b26c541074fecaedc1716b250a1ef, Light1, 0),
    (0x3b4b98b060ac42c2afa5b58cd77fa1e5, Light1, 1),
    (0x0e3fde45af774b5c971549d594bdf05e, Light1, 2),
    (0xc083e6e3fa7d4d7ba595ef9225afea82, Light1, 3),
    (0xd27102a983104765a935a1911b00ca55, Light1, 4),
    (0x5fd0f851ec5a4d38b0ad8093ec10f338, Light1, 5),
    (0x68d230f3cf8048598ce7a43ee81993b5, Light1, 6),
    (0x7e9639d4e3e24d3492845a2195b3d0d7, Light2, 0),
    (0x69012ecd51fc41f1aa8d1b2483cd663e, Light2, 1),
    (0x72833802fef14c798d5d14cf1eaf98d9, Light2, 2),
    (0xf2de63d5997a4646a3774702673a728d, Light2, 3),
    (0x17292a2ef33343fb96215cbbe7fdcdcb, Light2, 4),
    (0x5a111915be364e01a7e504b1672ead32, Light2, 5),
    (0x912c8c8551f0491e97743900afef0fd7, Light2, 6),
    (0x616da210fb5b4158b5e0feb733f419ba, Light3, 0),
    (0xbc89ef968cea46ff86c44ce0e7609802, Light3, 1),
    (0x5da37d80643444d0a0281b22a696006f, Light3, 2),
    (0x8799b23bec834686b30a512413b5e67a, Light3, 3),
    (0xed083ae646fa4a598fb09f97eb10719f, Light3, 4),
    (0xbdbed56947974df1a0f46aab3cd982d8, Light3, 5),
    (0xe8b1032cea384f05ba0d38afffc7bed3, Light3, 6),
    (0x793d81cf94f2401aba5792f5a7b2d0c5, Medium1, 0),
    (0xb301b821a1ff4177aee776d212191a09, Medium1, 1),
    (0x9dcaf9ed07dc4a118d7f57b35c25682e, Medium1, 2),
    (0x1fecb4d8db024dc6a0a24f2ebae1dc90, Medium1, 3),
    (0x1e17193346194e119a3ff7608df75f80, Medium1, 4),
    (0xfabfcf233b69468fb69f88f6de6a72f2, Medium1, 5),
    (0x10a1b5d59b994c35a422299274c87663, Medium1, 6),
    (0x073a0daa6af343ab8588cec1d06c72b9, Medium2, 0),
    (0x5c22544a7ee64342b04885bdc9fd1c3a, Medium2, 1),
    (0x21e4aea48dfa4a8987eb49c32662afe0, Medium2, 2),
    (0xf5ab1c696edb4ff4983f18bd219ef322, Medium2, 3),
    (0x00a15c55851742aab614e9b94910e393, Medium2, 4),
    (0x7df18680e05441ad8bc1d1aef772440d, Medium2, 5),
    (0x93296810a8854be3a3e76d5beea58f35, Medium2, 6),
    (0x8ec20e35a1764012bc5e935cfff8708e, Medium3, 0),
    (0x6e25e6493f164e02a73319d2cdbf48f0, Medium3, 1),
    (0x85be263cdbd74a20bb59aab30acaa65a, Medium3, 2),
    (0xeb344d849afb497ea393dc336ba19d2e, Medium3, 3),
    (0xeb9631b578f241c9869b9f39066f8104, Medium3, 4),
    (0x74c1a8a3306a4eb7a6b14f7e0eb9c5d6, Medium3, 5),
    (0x2a488322f2ba4b5b97480d474271808f, Medium3, 6),
    (0xd7ac3ccac7974891be02d94e43425b78, Medium4, 0),
    (0x69cf1ab219764502bf363ff5ea218861, Medium4, 1),
    (0x8a107856555442fbb03e39f5dbc370ba, Medium4, 2),
    (0x0505e3ef67ea436b97b20124c06ebd24, Medium4, 3),
    (0xc4b1156a380e4f78bdf5a606a8083bf9, Medium4, 4),
    (0x22838bef8bb2449884a7c5851f593df1, Medium4, 5),
    (0x16d9f66e5eb9488286fbdcbf35e3c3e4, Medium4, 6),
    (0xe8034e787f5d4c2eb375fc64b27bc917, Dark1, 0),
    (0x125e5076381047ddb79f674d7ad40c01, Dark1, 1),
    (0x37ce84f328c3443e9e9699cf82512b78, Dark1, 2),
    (0xd03447bb5d67496b8e87e561075ad55c, Dark1, 3),
    (0xe929f9f44a8f4326a1b422849713ddab, Dark1, 4),
    (0x8fd4443ef9894fc4a0c8d5a2af1f390b, Dark1, 5),
    (0xaf6068537671496a8e4fdf71f8ec918b, Dark1, 6),
    (0x5202b0cafc5444968bca5ef66a818d29, Dark2, 0),
    (0x0660b408b3cf4a9485fc2b1e0a45f4a2, Dark2, 1),
    (0x91ebbbccdad2459cbe2ef6de35cf9a28, Dark2, 3),
    (0x46f890a928074ebbb81db2aa78ec7f39, Dark2, 5),
];

pub(super) struct Preset {
    kind: Family,
    pub accent: u32,
    alternate: u32,
    neutral: bool,
    ink: u32,
    background: u32,
    light: u32,
    band: u32,
}

impl Preset {
    pub fn lookup(id: &str, theme: &Theme) -> Option<Self> {
        if id.is_empty() {
            return None;
        }
        let raw = id
            .trim()
            .trim_start_matches('{')
            .trim_end_matches('}')
            .replace('-', "");
        let key = u128::from_str_radix(&raw, 16).ok()?;
        let &(_, kind, index) = STYLES.iter().find(|(guid, _, _)| *guid == key)?;
        let ink = theme.value("tx1").unwrap_or(0);
        let background = theme.value("bg1").unwrap_or(0xffffff);
        let neutral = index == 0;
        let accent = if neutral {
            ink
        } else {
            theme.value(&format!("accent{index}")).unwrap_or(0x4472c4)
        };
        let alternate = if neutral {
            ink
        } else {
            theme
                .value(&format!("accent{}", index + 1))
                .unwrap_or(accent)
        };
        let light = if neutral {
            blend(background, accent, 0.095)
        } else {
            tint(accent, 0.2)
        };
        let band = if neutral {
            blend(background, accent, 0.2)
        } else {
            tint(accent, 0.4)
        };
        Some(Self {
            kind,
            accent,
            alternate,
            neutral,
            ink,
            background,
            light,
            band,
        })
    }
    pub fn cell(&self, [top, bottom, side, stripe]: [bool; 4], inside: [bool; 4]) -> Cascade {
        let Self {
            kind,
            accent: a,
            alternate,
            neutral,
            ink,
            background: bg,
            light,
            band,
        } = *self;
        let highlighted = top || side || bottom;
        let horizontal = top || bottom;
        let stripe = stripe && !horizontal;
        let fill = match kind {
            Plain | Grid => None,
            Theme1 if top => Some(a),
            Theme1 => stripe.then(|| blend(bg, a, 0.4)),
            Theme2 => Some(if stripe { blend(a, bg, 0.2) } else { a }),
            Light1 | Light3 => stripe.then(|| blend(bg, a, 0.2)),
            Light2 => top.then_some(a),
            Medium1 if top => Some(a),
            Medium1 => stripe.then_some(light),
            Medium2 => Some(if highlighted {
                a
            } else if stripe {
                band
            } else {
                light
            }),
            Medium3 if top || side => Some(a),
            Medium3 => stripe.then(|| blend(bg, ink, 0.095)),
            Medium4 if bottom => Some(blend(bg, ink, 0.095)),
            Dark2 if top => Some(alternate),
            Medium4 | Dark2 => Some(if stripe { band } else { light }),
            Dark1 if side => Some(if neutral {
                blend(bg, ink, 0.33)
            } else {
                blend(a, ink, 0.2)
            }),
            Dark1 if top => Some(ink),
            Dark1 if bottom => Some(a),
            Dark1 if neutral => Some(if stripe { band } else { light }),
            Dark1 => Some(blend(a, ink, if stripe { 0.333 } else { 0.5 })),
        };
        let color = match kind {
            Theme1 | Light2 | Medium1 | Dark2 if top => bg,
            Theme2 => bg,
            Medium2 if highlighted => bg,
            Medium3 if top || side => bg,
            Dark1 if top || !neutral => bg,
            Light3 | Medium4 if top => a,
            _ => ink,
        };
        let mut style = Cascade {
            ink: Some(color),
            bold: (kind != Plain && kind != Grid).then_some(highlighted),
            fill: fill.map(Paint::solid),
            ..Default::default()
        };
        for (i, is_inner) in inside.into_iter().enumerate() {
            let header_line = top && i == 3 || bottom && i == 2;
            let stroke = match kind {
                Plain | Dark2 => None,
                Grid => Some(ink),
                Theme1 | Light3 | Medium1 | Medium4 => Some(a),
                Theme2 | Medium2 => Some(bg),
                Light1 => ((i >= 2 && !is_inner) || header_line).then_some(a),
                Light2 => (!is_inner || header_line || i >= 2).then_some(a),
                Medium3 => {
                    ((i >= 2 && !is_inner) || header_line || (top && !is_inner)).then_some(ink)
                }
                Dark1 => header_line.then_some(bg),
            };
            style.edges[i] = stroke.map(|c| rule(c, if header_line { 1.5 } else { 0.9 }));
        }
        style
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_identifiers_are_distinct() {
        assert_eq!(
            STYLES
                .iter()
                .map(|s| s.0)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            74
        );
    }
}
