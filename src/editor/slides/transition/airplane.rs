//! Projected paper fold for the Office 2013 "airplane" preset.
//! The old document stays live up to the crease. Once the two flaps cover
//! the printed side we only draw the folded paper as four shaded triangles.
use super::*;

pub(super) struct Flight {
    pub paper: geometry::Box2,
    pub fold: f32,
    lift: f32,
}

fn ease(p: f32) -> f32 {
    let p = p.clamp(0., 1.);
    p * p * (3. - 2. * p)
}
impl Flight {
    pub fn at(page: Rect, elapsed: f32) -> Self {
        let fold = ease(elapsed / 0.50);
        let shrink = ease(elapsed / 0.68);
        let lift = ease((elapsed - 0.50) / 0.28);
        let travel = ((elapsed - 0.54) / 0.46).clamp(0., 1.);
        // Keep the nose on the fold axis until the wings meet. The launch
        // accelerates and arcs upwards instead of drifting at a constant rate.
        let bank = -24. * lift + 9. * travel;
        let center = page.center()
            + page.size()
                * vec2(
                    -0.055 * shrink + 0.91 * travel.powi(2),
                    0.045 * shrink - 0.50 * travel.powi(2),
                );
        let size = page.size() * ((1. - 0.55 * shrink) * (1. - 0.4 * travel));
        Self {
            paper: geometry::Box2 {
                angle: bank,
                ..geometry::Box2::new(Rect::from_center_size(center, size))
            },
            fold,
            lift,
        }
    }

    pub fn mask(&self) -> Option<Vec<Rect>> {
        if self.fold == 0. {
            return None;
        }
        // The two opaque folds already hide both corners. Clip the live
        // document to the remaining T with two disjoint rectangles. Only
        // the GPUI triangle edges touch the background, so the diagonal
        // cannot show stair steps or require multiple passes per row.
        let page = self.paper.rect;
        let joint = page.right() - page.width() * self.fold;
        let half = page.height() * self.fold * 0.5;
        Some(
            [
                Rect::from_min_max(page.min, pos2(joint, page.bottom())),
                Rect::from_min_max(
                    pos2(joint, page.top() + half),
                    pos2(page.right(), page.bottom() - half),
                ),
            ]
            .into_iter()
            .filter(|r| r.is_positive())
            .collect(),
        )
    }

    pub fn wings(&self, ui: &Pane) {
        if self.fold <= 0. {
            return;
        }
        let f = self.fold;
        let k = self.lift;
        let p = ui.painter();
        let face = |tri: [[f32; 2]; 3], color: u32, alpha: f32| {
            if alpha > 0. {
                let pts = tri.map(|point| self.paper.point(point)).to_vec();
                p.add(Primitive::convex_polygon(
                    pts,
                    rgb(color).fade(alpha),
                    Stroke::NONE,
                ));
            }
        };
        let nose = [1., 0.5];
        let tail = [0.18 * k, 0.5];
        let upper = [1. - f, 0.22 * k];
        let lower = [1. - f, 1. - 0.22 * k];
        let ridge = [0.09 * k, 0.5 + 0.22 * k];
        let keel = [0.16 * k, 0.5 + 0.11 * k];
        // Near and far flaps meet along the spine. Solid paper covers the
        // cropped slide exactly at fold=1, before the first banked frame.
        face(
            [upper, [1., f * 0.5], [1. - f + tail[0], f * 0.5]],
            0xd5dce4,
            1.,
        );
        face(
            [lower, [1., 1. - f * 0.5], [1. - f + tail[0], 1. - f * 0.5]],
            0xf2f4f6,
            1.,
        );
        face([tail, nose, ridge], 0x536376, k);
        face([ridge, nose, keel], 0x98a7b7, k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flight_has_continuous_fold_and_exits_the_viewport() {
        for size in [vec2(960., 540.), vec2(640., 480.), vec2(320., 540.)] {
            let page = Rect::from_min_size(pos2(24., 40.), size);
            let mut previous = f64::from(size.x * size.y);
            assert_eq!(Flight::at(page, 0.).paper.rect, page);
            for i in 1..50 {
                let state = Flight::at(page, i as f32 * 0.01);
                let mask = state.mask().unwrap();
                assert_eq!(mask.len(), 2);
                assert_eq!(mask[0].right(), mask[1].left());
                assert!(mask.iter().all(|r| r.is_positive()
                    && page.expand(0.01).contains(r.min)
                    && page.expand(0.01).contains(r.max)));
                let area: f64 = mask
                    .iter()
                    .map(|r| f64::from(r.width()) * f64::from(r.height()))
                    .sum();
                assert!(area < previous);
                let expect = state.paper.rect.size();
                let ideal = f64::from(expect.x * expect.y * (1. - state.fold.powi(2)));
                assert!((area - ideal).abs() < 0.125, "{i}: {area} versus {ideal}");
                previous = area;
            }
            let end = Flight::at(page, 1.);
            assert_eq!(end.fold, 1.);
            assert!(end.paper.point([0., 0.]).x > page.right());
        }
    }
}
