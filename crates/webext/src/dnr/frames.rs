// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use rustc_hash::FxHashMap;

use super::engine::{AncestorFrame, FrameAllow, Outcome, RequestDetails};

#[derive(Clone, Debug)]
struct FrameEntry {
    parent: Option<i64>,
    url: String,
    allows: Vec<FrameAllow>,
}

#[derive(Default, Debug)]
pub struct FrameTracker {
    frames: FxHashMap<(i64, i64), FrameEntry>,
}

impl FrameTracker {
    pub fn new() -> Self {
        FrameTracker::default()
    }

    pub fn on_navigation_committed(
        &mut self,
        tab_id: i64,
        frame_id: i64,
        parent_frame_id: Option<i64>,
        url: &str,
        outcome: &Outcome,
    ) {
        if parent_frame_id.is_none() {
            self.frames.retain(|(t, _), _| *t != tab_id);
        } else {
            self.remove_descendants(tab_id, frame_id);
        }
        self.frames.insert(
            (tab_id, frame_id),
            FrameEntry {
                parent: parent_frame_id,
                url: url.to_string(),
                allows: outcome.frame_allows.clone(),
            },
        );
    }

    fn remove_descendants(&mut self, tab_id: i64, frame_id: i64) {
        let mut stack = vec![frame_id];
        while let Some(f) = stack.pop() {
            let kids: Vec<i64> = self
                .frames
                .iter()
                .filter(|((t, _), e)| *t == tab_id && e.parent == Some(f))
                .map(|((_, id), _)| *id)
                .collect();
            for k in kids {
                self.frames.remove(&(tab_id, k));
                stack.push(k);
            }
        }
    }

    pub fn on_frame_removed(&mut self, tab_id: i64, frame_id: i64) {
        self.remove_descendants(tab_id, frame_id);
        self.frames.remove(&(tab_id, frame_id));
    }

    pub fn on_tab_removed(&mut self, tab_id: i64) {
        self.frames.retain(|(t, _), _| *t != tab_id);
    }

    pub fn ancestry(&self, tab_id: i64, frame_id: i64) -> Vec<AncestorFrame> {
        let mut out = Vec::new();
        let mut cur = Some(frame_id);
        let mut guard = 0;
        while let Some(f) = cur {
            let Some(e) = self.frames.get(&(tab_id, f)) else {
                break;
            };
            out.push(AncestorFrame {
                url: e.url.clone(),
                initiator: None,
                is_main_frame: e.parent.is_none(),
                allows: Some(e.allows.clone()),
            });
            cur = e.parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        out
    }

    pub fn attach(&self, details: &mut RequestDetails, frame_id: i64) {
        details.ancestors = self.ancestry(details.tab_id, frame_id);
    }
}
