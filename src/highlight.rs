// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::OnceLock;

use syntect::highlighting::{FontStyle, HighlightIterator, HighlightState, Highlighter, Theme};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet, SyntaxSetBuilder};

use crate::languages::{self, Language};

pub struct Assets {
    pub set: SyntaxSet,
    pub dark: Theme,
    pub light: Theme,
}

static ASSETS: OnceLock<Assets> = OnceLock::new();
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn build() -> Assets {
    let mut builder: SyntaxSetBuilder = two_face::syntax::extra_newlines().into_builder();
    for language in languages::LANGUAGES {
        if let Some(yaml) = languages::grammar(language) {
            match syntect::parsing::SyntaxDefinition::load_from_str(&yaml, true, None) {
                Ok(definition) => builder.add(definition),
                Err(error) => tracing::warn!("grammar for {} did not load: {error}", language.name),
            }
        }
    }
    let themes = two_face::theme::extra();
    Assets {
        set: builder.build(),
        dark: themes.get(two_face::theme::EmbeddedThemeName::OneHalfDark).clone(),
        light: themes.get(two_face::theme::EmbeddedThemeName::OneHalfLight).clone(),
    }
}

pub fn warm(on_ready: std::sync::Arc<dyn Fn() + Send + Sync>) {
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("mimir-syntax".into()).spawn(move || {
        let _ = ASSETS.set(build());
        on_ready();
    });
}

pub fn assets() -> Option<&'static Assets> {
    ASSETS.get()
}

pub fn syntax_for<'a>(assets: &'a Assets, language: &Language) -> &'a SyntaxReference {
    let name = if language.syntax.is_empty() { language.name } else { language.syntax };
    assets.set.find_syntax_by_name(name).unwrap_or_else(|| assets.set.find_syntax_plain_text())
}

#[derive(Clone, Copy, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub color: egui::Color32,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Default)]
pub struct Cache {
    key: Option<(&'static str, bool)>,
    states: Vec<(ParseState, HighlightState)>,
    spans: Vec<Option<Vec<Span>>>,
}

impl Cache {
    pub fn invalidate_from(&mut self, line: usize) {
        self.states.truncate(line + 1);
        self.spans.truncate(line);
    }

    pub fn clear(&mut self) {
        self.states.clear();
        self.spans.clear();
    }

    pub fn ensure(&mut self, lines: &[String], language: &'static Language, dark: bool, upto: usize, budget: usize) -> bool {
        let Some(assets) = assets() else {
            return false;
        };
        if self.key != Some((language.name, dark)) {
            self.key = Some((language.name, dark));
            self.clear();
        }
        let theme = if dark { &assets.dark } else { &assets.light };
        let highlighter = Highlighter::new(theme);
        if self.states.is_empty() {
            let syntax = syntax_for(assets, language);
            self.states.push((ParseState::new(syntax), HighlightState::new(&highlighter, ScopeStack::new())));
        }
        let target = upto.min(lines.len());
        let mut done = 0;
        let mut text = String::new();
        while self.spans.len() < target {
            if done >= budget {
                return false;
            }
            let index = self.spans.len();
            let (mut parse, mut highlight) = self.states[index].clone();
            text.clear();
            text.push_str(&lines[index]);
            text.push('\n');
            let mut spans = Vec::new();
            match parse.parse_line(&text, &assets.set) {
                Ok(ops) => {
                    let mut offset = 0;
                    for (style, piece) in HighlightIterator::new(&mut highlight, &ops, &text, &highlighter) {
                        let end = (offset + piece.len()).min(lines[index].len());
                        if end > offset {
                            spans.push(Span {
                                start: offset,
                                end,
                                color: egui::Color32::from_rgba_unmultiplied(style.foreground.r, style.foreground.g, style.foreground.b, 255),
                                italic: style.font_style.contains(FontStyle::ITALIC),
                                underline: style.font_style.contains(FontStyle::UNDERLINE),
                            });
                        }
                        offset += piece.len();
                    }
                },
                Err(_) => {
                    let syntax = syntax_for(assets, language);
                    parse = ParseState::new(syntax);
                },
            }
            self.spans.push(Some(spans));
            self.states.push((parse, highlight));
            done += 1;
        }
        true
    }

    pub fn spans(&self, line: usize) -> Option<&[Span]> {
        self.spans.get(line).and_then(|spans| spans.as_deref())
    }
}

pub fn background(dark: bool) -> Option<egui::Color32> {
    let assets = assets()?;
    let theme = if dark { &assets.dark } else { &assets.light };
    theme.settings.background.map(|color| egui::Color32::from_rgb(color.r, color.g, color.b))
}
