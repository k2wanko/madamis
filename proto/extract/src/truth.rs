use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Event {
    pub name: String,
    pub start: u32,
    pub end: Option<u32>,
    pub place: String,
    pub who: Vec<String>,
    pub death: Option<String>,
}

#[derive(Default)]
struct EventBuilder {
    name: String,
    start: Option<u32>,
    end: Option<u32>,
    place: Option<String>,
    who: Vec<String>,
    death: Option<String>,
}

pub fn load_events(path: &Path) -> Result<Vec<Event>, Box<dyn Error>> {
    let source = fs::read_to_string(path)?;
    let mut variables: HashMap<String, Vec<String>> = HashMap::new();
    let mut events = Vec::new();
    let mut current: Option<EventBuilder> = None;
    for raw in source.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("let ") {
            if let Some((name, value)) = rest.split_once('=') {
                variables.insert(name.trim().to_string(), quoted_items(value));
            }
        } else if let Some(rest) = line.strip_prefix("event ") {
            current = Some(EventBuilder {
                name: quoted_items(rest).into_iter().next().unwrap_or_default(),
                ..Default::default()
            });
        } else if line == "}" {
            if let Some(builder) = current.take() {
                events.push(Event {
                    name: builder.name,
                    start: builder.start.ok_or("event without time")?,
                    end: builder.end,
                    place: builder.place.ok_or("event without place")?,
                    who: builder.who,
                    death: builder.death,
                });
            }
        } else if let Some(builder) = current.as_mut() {
            if let Some(value) = line.strip_prefix("at:") {
                let (start, end) = parse_time_range(value.trim())?;
                builder.start = Some(start);
                builder.end = end;
            } else if let Some(value) = line.strip_prefix("place:") {
                builder.place = quoted_items(value).into_iter().next();
            } else if let Some(value) = line.strip_prefix("who:") {
                let value = value.trim();
                builder.who = match variables.get(value) {
                    Some(items) => items.clone(),
                    None => quoted_items(value),
                };
            } else if let Some(value) = line.strip_prefix("death:") {
                builder.death = quoted_items(value).into_iter().next();
            }
        }
    }
    Ok(events)
}

fn quoted_items(text: &str) -> Vec<String> {
    text.split('"')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, item)| item.to_string())
        .collect()
}

fn parse_clock(text: &str) -> Result<u32, Box<dyn Error>> {
    let (hour, minute) = text.trim().split_once(':').ok_or("bad time")?;
    Ok(hour.parse::<u32>()? * 60 + minute.parse::<u32>()?)
}

fn parse_time_range(text: &str) -> Result<(u32, Option<u32>), Box<dyn Error>> {
    match text.split_once("..") {
        Some((start, end)) => Ok((parse_clock(start)?, Some(parse_clock(end)?))),
        None => Ok((parse_clock(text)?, None)),
    }
}
