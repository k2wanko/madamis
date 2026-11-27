use crate::entities::Entities;
use lindera::dictionary::{DictionaryBuilder, load_dictionary};
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use std::borrow::Cow;
use std::error::Error;
use std::io::Cursor;

#[derive(Clone, Debug)]
pub struct Tok {
    pub surface: String,
    pub pos: String,
    pub pos1: String,
    pub base: String,
}

impl Tok {
    pub fn is_pos(&self, pos: &str) -> bool {
        self.pos == pos
    }

    pub fn is_surface(&self, surface: &str) -> bool {
        self.surface == surface
    }
}

pub struct Analyzer {
    segmenter: Segmenter,
}

impl Analyzer {
    pub fn new(entities: &Entities) -> Result<Self, Box<dyn Error>> {
        let dictionary = load_dictionary("embedded://ipadic")?;
        let metadata = (*dictionary.metadata).clone();
        let csv = entities.user_dictionary_csv();
        let user_dictionary =
            DictionaryBuilder::new(metadata).build_user_dict_from_reader(Cursor::new(csv))?;
        let segmenter = Segmenter::new(Mode::Normal, dictionary, Some(user_dictionary));
        Ok(Self { segmenter })
    }

    pub fn tokenize(&self, text: &str) -> Result<Vec<Tok>, Box<dyn Error>> {
        let mut tokens = self.segmenter.segment(Cow::Borrowed(text))?;
        let mut result = Vec::with_capacity(tokens.len());
        for token in tokens.iter_mut() {
            let surface = token.surface.to_string();
            let details = token.details();
            let field = |index: usize| details.get(index).copied().unwrap_or("*").to_string();
            let base = match field(6).as_str() {
                "*" | "" => surface.clone(),
                other => other.to_string(),
            };
            result.push(Tok {
                surface,
                pos: field(0),
                pos1: field(1),
                base,
            });
        }
        Ok(result)
    }
}

pub fn normalize_spaces(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' {
            let prev = if i > 0 { Some(chars[i - 1]) } else { None };
            let next = chars.get(i + 1).copied();
            let adjacent_wide = |ch: Option<char>| ch.is_some_and(|x| !x.is_ascii());
            let adjacent_digit = |ch: Option<char>| ch.is_some_and(|x| x.is_ascii_digit());
            if adjacent_wide(prev)
                || adjacent_wide(next)
                || adjacent_digit(prev)
                || adjacent_digit(next)
            {
                continue;
            }
        }
        out.push(c);
    }
    out
}
