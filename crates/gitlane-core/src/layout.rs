//! Lane layout for the commit graph. Pure: rows are `usize`, no git.

use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegKind {
    Pass,
    ToNode,
    FromNode,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub kind: SegKind,
    pub lane: u16,
    pub color: u16,
}

pub struct Layout {
    nodes: Vec<(u16, u16)>,
    seg_offsets: Vec<u32>,
    segs: Vec<Segment>,
    width: u16,
}

impl Layout {
    /// `parents_of(row, out)` pushes the parent ROWS of `row` in commit parent order.
    /// Precondition: every parent row > row. Parents outside the view are not pushed.
    ///
    /// Panics if more than 65,535 lanes are open at once. Colours are palette indices and
    /// wrap around at 65,536.
    pub fn compute(n: usize, parents_of: &mut dyn FnMut(usize, &mut Vec<usize>)) -> Layout {
        let mut nodes: Vec<(u16, u16)> = Vec::with_capacity(n);
        let mut seg_offsets: Vec<u32> = Vec::with_capacity(n + 1);
        let mut segs: Vec<Segment> = Vec::with_capacity(n.saturating_add(n / 2));
        let mut width = 0usize;
        // lanes[i] = Some((row this lane expects next, colour))
        let mut lanes: Vec<Option<(usize, u16)>> = Vec::new();
        let mut next_color: u16 = 0;
        let mut parents: Vec<usize> = Vec::new();
        let mut hits: Vec<usize> = Vec::new();

        // Colours are palette indices: the counter wraps instead of panicking.
        let take_color = |next_color: &mut u16| -> u16 {
            let c = *next_color;
            *next_color = c.wrapping_add(1);
            c
        };
        let first_free = |lanes: &mut Vec<Option<(usize, u16)>>| -> usize {
            match lanes.iter().position(Option::is_none) {
                Some(i) => i,
                None => {
                    assert!(
                        lanes.len() < u16::MAX as usize,
                        "graph needs more than 65,535 lanes"
                    );
                    lanes.push(None);
                    lanes.len() - 1
                }
            }
        };

        for r in 0..n {
            seg_offsets.push(u32::try_from(segs.len()).expect("too many segments"));
            hits.clear();
            hits.extend(
                lanes
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| matches!(l, Some((e, _)) if *e == r))
                    .map(|(i, _)| i),
            );
            let (lane, color) = match hits.first() {
                Some(&i) => (i, lanes[i].unwrap().1),
                None => {
                    let i = first_free(&mut lanes);
                    (i, take_color(&mut next_color))
                }
            };
            nodes.push((lane as u16, color));

            for (i, l) in lanes.iter().enumerate() {
                if let Some((e, c)) = l {
                    if *e != r {
                        segs.push(Segment {
                            kind: SegKind::Pass,
                            lane: i as u16,
                            color: *c,
                        });
                    }
                }
            }
            for &i in &hits {
                let c = lanes[i].unwrap().1;
                segs.push(Segment {
                    kind: SegKind::ToNode,
                    lane: i as u16,
                    color: c,
                });
                lanes[i] = None;
            }

            parents.clear();
            parents_of(r, &mut parents);
            for (j, &p) in parents.iter().enumerate() {
                if j == 0 {
                    lanes[lane] = Some((p, color));
                    segs.push(Segment {
                        kind: SegKind::FromNode,
                        lane: lane as u16,
                        color,
                    });
                } else if let Some(i) = lanes
                    .iter()
                    .position(|l| matches!(l, Some((e, _)) if *e == p))
                {
                    let c = lanes[i].unwrap().1;
                    segs.push(Segment {
                        kind: SegKind::FromNode,
                        lane: i as u16,
                        color: c,
                    });
                } else {
                    let i = first_free(&mut lanes);
                    let c = take_color(&mut next_color);
                    lanes[i] = Some((p, c));
                    segs.push(Segment {
                        kind: SegKind::FromNode,
                        lane: i as u16,
                        color: c,
                    });
                }
            }

            while matches!(lanes.last(), Some(None)) {
                lanes.pop();
            }
            width = width.max(lanes.len()).max(lane + 1);
        }
        seg_offsets.push(u32::try_from(segs.len()).expect("too many segments"));
        Layout {
            nodes,
            seg_offsets,
            segs,
            width: width as u16,
        }
    }

    pub fn node(&self, row: usize) -> (u16, u16) {
        self.nodes[row]
    }

    pub fn segments(&self, row: usize) -> &[Segment] {
        &self.segs[self.seg_offsets[row] as usize..self.seg_offsets[row + 1] as usize]
    }

    pub fn width(&self) -> u16 {
        self.width
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SegKind::*;

    fn seg(kind: SegKind, lane: u16, color: u16) -> Segment {
        Segment { kind, lane, color }
    }

    fn layout_of(parents: &[&[usize]]) -> Layout {
        Layout::compute(parents.len(), &mut |r, out| {
            out.extend_from_slice(parents[r])
        })
    }

    #[test]
    fn linear() {
        let l = layout_of(&[&[1], &[2], &[]]);
        for r in 0..3 {
            assert_eq!(l.node(r), (0, 0));
        }
        assert_eq!(l.segments(0), [seg(FromNode, 0, 0)]);
        assert_eq!(l.segments(1), [seg(ToNode, 0, 0), seg(FromNode, 0, 0)]);
        assert_eq!(l.segments(2), [seg(ToNode, 0, 0)]);
        assert_eq!(l.width(), 1);
    }

    #[test]
    fn branch_and_merge() {
        let l = layout_of(&[&[2, 1], &[3], &[3], &[]]);
        assert_eq!(l.node(0), (0, 0));
        assert_eq!(l.segments(0), [seg(FromNode, 0, 0), seg(FromNode, 1, 1)]);
        assert_eq!(l.node(1), (1, 1));
        assert_eq!(
            l.segments(1),
            [seg(Pass, 0, 0), seg(ToNode, 1, 1), seg(FromNode, 1, 1)]
        );
        assert_eq!(l.node(2), (0, 0));
        assert_eq!(
            l.segments(2),
            [seg(Pass, 1, 1), seg(ToNode, 0, 0), seg(FromNode, 0, 0)]
        );
        assert_eq!(l.node(3), (0, 0));
        assert_eq!(l.segments(3), [seg(ToNode, 0, 0), seg(ToNode, 1, 1)]);
        assert_eq!(l.width(), 2);
    }

    #[test]
    fn freed_slot_is_reused() {
        let l = layout_of(&[&[], &[]]);
        assert_eq!(l.node(0), (0, 0));
        assert_eq!(l.node(1), (0, 1));
        assert_eq!(l.width(), 1);
    }

    #[test]
    fn merge_into_existing_lane() {
        let l = layout_of(&[&[2], &[3, 2], &[3], &[]]);
        assert_eq!(l.node(1), (1, 1));
        assert_eq!(
            l.segments(1),
            [seg(Pass, 0, 0), seg(FromNode, 1, 1), seg(FromNode, 0, 0)]
        );
        assert_eq!(
            l.segments(2),
            [seg(Pass, 1, 1), seg(ToNode, 0, 0), seg(FromNode, 0, 0)]
        );
        assert_eq!(l.segments(3), [seg(ToNode, 0, 0), seg(ToNode, 1, 1)]);
        for r in 0..4 {
            assert!(l.node(r).1 != 2);
            assert!(l.segments(r).iter().all(|s| s.color != 2));
        }
        assert_eq!(l.width(), 2);
    }

    #[test]
    fn colour_counter_wraps_without_panic() {
        let l = Layout::compute(70_000, &mut |_, _| {});
        assert_eq!(l.node(65_535), (0, 65_535));
        assert_eq!(l.node(65_536), (0, 0));
        assert_eq!(l.node(69_999), (0, (69_999u32 % 65_536) as u16));
        assert_eq!(l.width(), 1);
    }

    #[test]
    fn empty_layout_has_zero_width() {
        let l = layout_of(&[]);
        assert_eq!(l.width(), 0);
    }

    #[test]
    fn duplicate_parent_is_safe() {
        let l = layout_of(&[&[1, 1], &[]]);
        assert_eq!(l.segments(0), [seg(FromNode, 0, 0), seg(FromNode, 0, 0)]);
        assert_eq!(l.segments(1), [seg(ToNode, 0, 0)]);
        assert_eq!(l.width(), 1);
    }

    /// xorshift64*, fixed seeds, no dependencies.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545F4914F6CDD1D)
        }
    }

    /// Random DAG: each row gets up to `max_parents` distinct parents, all > row,
    /// at most `far` rows away (keeps the lane count realistic for big graphs).
    fn random_dag(seed: u64, n: usize, max_parents: u64, far: usize) -> Vec<Vec<usize>> {
        let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        (0..n)
            .map(|r| {
                let k = (rng.next() % (max_parents + 1)) as usize;
                let mut ps: Vec<usize> = Vec::new();
                if r + 1 < n {
                    for _ in 0..k {
                        // Mostly near parents, sometimes far ones.
                        let span = if rng.next().is_multiple_of(4) {
                            (n - r - 1).min(far)
                        } else {
                            (n - r - 1).min(8)
                        };
                        let p = r + 1 + (rng.next() as usize % span);
                        if !ps.contains(&p) {
                            ps.push(p);
                        }
                    }
                }
                ps
            })
            .collect()
    }

    #[test]
    fn continuity_property() {
        use std::collections::BTreeSet;
        for seed in 1..=50u64 {
            let dag = random_dag(seed, 200, 3, 200);
            let l = Layout::compute(200, &mut |r, out| out.extend_from_slice(&dag[r]));
            let set = |r: usize, kinds: [SegKind; 2]| -> BTreeSet<u16> {
                l.segments(r)
                    .iter()
                    .filter(|s| kinds.contains(&s.kind))
                    .map(|s| s.lane)
                    .collect()
            };
            for r in 0..199 {
                assert_eq!(
                    set(r, [Pass, FromNode]),
                    set(r + 1, [Pass, ToNode]),
                    "seed {seed} row {r}"
                );
            }
            for r in 0..200 {
                assert!(l.node(r).0 < l.width(), "seed {seed} row {r}");
                assert!(l.segments(r).iter().all(|s| s.lane < l.width()));
            }
        }
    }

    #[test]
    #[ignore]
    fn perf_100k_rows() {
        let dag = random_dag(7, 100_000, 2, 40);
        let t = std::time::Instant::now();
        let l = Layout::compute(dag.len(), &mut |r, out| out.extend_from_slice(&dag[r]));
        let el = t.elapsed();
        println!(
            "layout 100k rows: {el:?}, segs={}, width={}",
            l.segs.len(),
            l.width()
        );
        assert!(el.as_millis() < 150, "too slow: {el:?}");
    }
}
