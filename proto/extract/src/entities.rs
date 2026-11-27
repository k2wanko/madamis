use serde::Deserialize;
use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
struct PersonDef {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    relative_aliases: Vec<RelativeAlias>,
    room: String,
}

#[derive(Deserialize)]
struct RelativeAlias {
    surface: String,
    viewpoints: Vec<String>,
}

#[derive(Deserialize)]
struct PlaceDef {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Deserialize)]
struct EntitiesFile {
    persons: Vec<PersonDef>,
    places: Vec<PlaceDef>,
    own_room_aliases: Vec<String>,
    speaker_pronouns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entity {
    Person(String),
    Place(String),
    OwnRoom,
    Speaker,
}

pub const PERSON_POS: &str = "カスタム人物";
pub const PLACE_POS: &str = "カスタム場所";
const DOOR_POS: &str = "カスタム扉";
const OWN_ROOM_ALIASES: &[&str] = &["自分の部屋", "自室"];
const SPEAKER_PRONOUNS: &[&str] = &["あなた"];
const COMMON_NOUN_CONTEXT_ID: u16 = 1285;
const PROPER_NOUN_PERSON_CONTEXT_ID: u16 = 1291;
const COST_PER_CHAR: i32 = -10000;
const MIN_USER_WORD_COST: i32 = -30000;

pub struct Entities {
    persons: Vec<PersonDef>,
    surface_to_place: HashMap<String, String>,
    surface_to_person: HashMap<String, Vec<(String, Vec<String>)>>,
    own_room_aliases: Vec<String>,
    speaker_pronouns: Vec<String>,
    door_surfaces: Vec<String>,
}

pub struct PersonSpec {
    pub name: String,
    pub aliases: Vec<(String, Option<String>)>,
    pub room: String,
}

pub struct PlaceSpec {
    pub name: String,
    pub aliases: Vec<String>,
}

impl Entities {
    pub fn from_tables(persons: &[PersonSpec], places: &[PlaceSpec], doors: &[String]) -> Self {
        let file = EntitiesFile {
            persons: persons
                .iter()
                .map(|p| PersonDef {
                    id: p.name.clone(),
                    aliases: p
                        .aliases
                        .iter()
                        .filter(|(_, viewpoint)| viewpoint.is_none())
                        .map(|(surface, _)| surface.clone())
                        .collect(),
                    relative_aliases: p
                        .aliases
                        .iter()
                        .filter_map(|(surface, viewpoint)| {
                            viewpoint.as_ref().map(|v| RelativeAlias {
                                surface: surface.clone(),
                                viewpoints: vec![v.clone()],
                            })
                        })
                        .collect(),
                    room: p.room.clone(),
                })
                .collect(),
            places: places
                .iter()
                .map(|p| PlaceDef {
                    id: p.name.clone(),
                    aliases: p.aliases.clone(),
                })
                .collect(),
            own_room_aliases: OWN_ROOM_ALIASES.iter().map(|s| s.to_string()).collect(),
            speaker_pronouns: SPEAKER_PRONOUNS.iter().map(|s| s.to_string()).collect(),
        };
        let mut entities = Self::build(file);
        entities.door_surfaces = doors
            .iter()
            .filter(|d| !entities.surface_to_place.contains_key(*d))
            .cloned()
            .collect();
        entities
    }

    pub fn person_id(&self, surface: &str) -> Option<&str> {
        self.persons
            .iter()
            .find(|p| p.id == surface || p.aliases.iter().any(|a| a == surface))
            .map(|p| p.id.as_str())
    }

    pub fn place_id(&self, surface: &str) -> Option<&str> {
        self.surface_to_place.get(surface).map(|s| s.as_str())
    }

    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let file: EntitiesFile = serde_json::from_str(&fs::read_to_string(path)?)?;
        Ok(Self::build(file))
    }

    fn build(file: EntitiesFile) -> Self {
        let mut surface_to_place = HashMap::new();
        for place in &file.places {
            surface_to_place.insert(place.id.clone(), place.id.clone());
            for alias in &place.aliases {
                surface_to_place.insert(alias.clone(), place.id.clone());
            }
        }
        let mut surface_to_person: HashMap<String, Vec<(String, Vec<String>)>> = HashMap::new();
        for person in &file.persons {
            let mut add = |surface: &str, viewpoints: Vec<String>| {
                surface_to_person
                    .entry(surface.to_string())
                    .or_default()
                    .push((person.id.clone(), viewpoints));
            };
            add(&person.id, Vec::new());
            for alias in &person.aliases {
                add(alias, Vec::new());
            }
            for relative in &person.relative_aliases {
                add(&relative.surface, relative.viewpoints.clone());
            }
        }
        Self {
            persons: file.persons,
            surface_to_place,
            surface_to_person,
            own_room_aliases: file.own_room_aliases,
            speaker_pronouns: file.speaker_pronouns,
            door_surfaces: Vec::new(),
        }
    }

    pub fn room_of(&self, person_id: &str) -> Option<&str> {
        self.persons
            .iter()
            .find(|p| p.id == person_id)
            .map(|p| p.room.as_str())
    }

    pub fn user_dictionary_csv(&self) -> String {
        let row = |surface: &str, context_id: u16, pos: &str| {
            let chars = surface.chars().count() as i32;
            let cost = (COST_PER_CHAR * chars).max(MIN_USER_WORD_COST);
            format!(
                "{surface},{context_id},{context_id},{cost},{pos},*,*,*,*,*,{surface},{surface},{surface}"
            )
        };
        let mut rows: Vec<String> = Vec::new();
        for surface in self.surface_to_person.keys() {
            rows.push(row(surface, PROPER_NOUN_PERSON_CONTEXT_ID, PERSON_POS));
        }
        for surface in self.surface_to_place.keys() {
            rows.push(row(surface, COMMON_NOUN_CONTEXT_ID, PLACE_POS));
        }
        for surface in &self.own_room_aliases {
            rows.push(row(surface, COMMON_NOUN_CONTEXT_ID, PLACE_POS));
        }
        for surface in &self.door_surfaces {
            rows.push(row(surface, COMMON_NOUN_CONTEXT_ID, DOOR_POS));
        }
        rows.sort();
        rows.join("\n")
    }

    pub fn resolve(&self, surface: &str, pos: &str, viewpoint: &str) -> Option<Entity> {
        if pos == PERSON_POS {
            return self.surface_to_person.get(surface).and_then(|candidates| {
                candidates
                    .iter()
                    .find(|(_, viewpoints)| {
                        viewpoints.is_empty() || viewpoints.iter().any(|v| v == viewpoint)
                    })
                    .map(|(id, _)| Entity::Person(id.clone()))
            });
        }
        if pos == PLACE_POS {
            if self.own_room_aliases.iter().any(|a| a == surface) {
                return Some(Entity::OwnRoom);
            }
            return self
                .surface_to_place
                .get(surface)
                .map(|id| Entity::Place(id.clone()));
        }
        if self.speaker_pronouns.iter().any(|p| p == surface) && pos == "名詞" {
            return Some(Entity::Speaker);
        }
        None
    }
}
