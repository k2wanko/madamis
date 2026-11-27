use crate::check::{APPROX_TOLERANCE_MINUTES, Approx, Diagnostic, Presence, Related, Severity};
use crate::rules::format_day_span;
use crate::scenario::{TIMELINE_FILE, TimelineRow, TravelGraph};
use std::collections::BTreeMap;

const MINUTE_ROUNDING_SLACK_SECONDS: i64 = 59;

pub struct Stay {
    pub person: String,
    pub place: String,
    pub start: i64,
    pub end: i64,
    pub early: i64,
    pub late: i64,
    pub file: String,
    pub line: usize,
}

pub struct Timing {
    pub stays: usize,
    pub constraints: usize,
    pub diagnostics: Vec<Diagnostic>,
}

struct Edge {
    from: usize,
    to: usize,
    weight: i64,
}

pub fn stays_of(rows: &[TimelineRow], presences: &[Presence]) -> Vec<Stay> {
    let mut stays: Vec<Stay> = rows
        .iter()
        .map(|row| Stay {
            person: row.person.clone(),
            place: row.place.clone(),
            start: row.start as i64 * 60,
            end: row.end as i64 * 60,
            early: 0,
            late: 0,
            file: TIMELINE_FILE.to_string(),
            line: row.line,
        })
        .collect();
    let tolerance = APPROX_TOLERANCE_MINUTES as i64 * 60;
    for presence in presences {
        let (early, late) = match presence.approx {
            Approx::Exact => (0, 0),
            Approx::Around => (tolerance, tolerance),
            Approx::After => (0, tolerance),
        };
        for person in &presence.who {
            stays.push(Stay {
                person: person.clone(),
                place: presence.place.clone(),
                start: presence.start as i64 * 60,
                end: presence.end as i64 * 60,
                early,
                late,
                file: presence.file.clone(),
                line: presence.line,
            });
        }
    }
    stays
}

fn negative_cycle(nodes: usize, edges: &[Edge]) -> Option<Vec<usize>> {
    let mut distance = vec![0i64; nodes];
    let mut parent = vec![usize::MAX; nodes];
    let mut last = None;
    for _ in 0..nodes {
        last = None;
        for (index, edge) in edges.iter().enumerate() {
            if distance[edge.from] + edge.weight < distance[edge.to] {
                distance[edge.to] = distance[edge.from] + edge.weight;
                parent[edge.to] = index;
                last = Some(edge.to);
            }
        }
        last?;
    }
    let mut node = last?;
    for _ in 0..nodes {
        node = edges[parent[node]].from;
    }
    let start = node;
    let mut cycle = vec![start];
    node = edges[parent[start]].from;
    while node != start {
        cycle.push(node);
        node = edges[parent[node]].from;
    }
    Some(cycle)
}

fn clock(seconds: i64) -> String {
    let minutes = (seconds.div_euclid(60)) as u32;
    format_day_span(minutes, minutes)
}

pub fn solve(stays: &[Stay], graph: &TravelGraph) -> Timing {
    let mut by_person: BTreeMap<&str, Vec<&Stay>> = BTreeMap::new();
    for stay in stays {
        by_person.entry(&stay.person).or_default().push(stay);
    }
    let mut timing = Timing {
        stays: stays.len(),
        constraints: 0,
        diagnostics: Vec::new(),
    };
    for (person, mut own) in by_person {
        own.sort_by_key(|stay| (stay.start, stay.end, stay.line));
        let arrive = |index: usize| 1 + 2 * index;
        let leave = |index: usize| 2 + 2 * index;
        let mut edges = Vec::new();
        for (index, stay) in own.iter().enumerate() {
            edges.push(Edge { from: 0, to: arrive(index), weight: stay.start + stay.late });
            edges.push(Edge { from: leave(index), to: 0, weight: -(stay.end - stay.early) });
            edges.push(Edge { from: leave(index), to: arrive(index), weight: 0 });
            for (later, next) in own.iter().enumerate().skip(index + 1) {
                if next.place == stay.place {
                    continue;
                }
                let Some((seconds, _)) = graph.shortest(&stay.place, &next.place) else {
                    continue;
                };
                edges.push(Edge {
                    from: arrive(later),
                    to: leave(index),
                    weight: -(seconds as i64 - MINUTE_ROUNDING_SLACK_SECONDS).max(0),
                });
            }
        }
        timing.constraints += edges.len();
        let Some(cycle) = negative_cycle(1 + 2 * own.len(), &edges) else {
            continue;
        };
        let mut involved: Vec<usize> = cycle.iter().filter(|node| **node > 0).map(|node| (node - 1) / 2).collect();
        involved.sort_unstable();
        involved.dedup();
        let describe = |stay: &Stay| {
            let slack = match (stay.early, stay.late) {
                (0, 0) => String::new(),
                (early, late) => format!("(前に {} 分、後ろに {} 分の幅)", early / 60, late / 60),
            };
            format!(
                "{}:{} {} に {}{slack}",
                stay.file,
                stay.line,
                match stay.start == stay.end {
                    true => clock(stay.start),
                    false => format!("{}〜{}", clock(stay.start), clock(stay.end)),
                },
                stay.place
            )
        };
        let first = own[involved[0]];
        timing.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "time-infeasible",
            file: first.file.clone(),
            line: first.line,
            message: format!(
                "{person} についての {} つの記述を、同時に満たす時刻の割り当てがない",
                involved.len()
            ),
            related: involved[1..]
                .iter()
                .map(|index| Related {
                    file: own[*index].file.clone(),
                    line: own[*index].line,
                    mark: String::new(),
                    label: format!("{person} が {} にいる", own[*index].place),
                })
                .collect(),
            notes: vec![format!(
                "矛盾する記述の組(差分制約の負の閉路):\n{}",
                involved.iter().map(|index| describe(own[*index])).collect::<Vec<_>>().join("\n")
            )],
            help: vec!["どれかの時刻か場所を直す。場所の間の移動時間も合わせて見る".to_string()],
            ..Default::default()
        });
    }
    timing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Edge as Door, Place, World};

    fn graph(doors: &[(&str, &str, u32)]) -> TravelGraph {
        let mut names: Vec<&str> = doors.iter().flat_map(|(a, b, _)| [*a, *b]).collect();
        names.sort_unstable();
        names.dedup();
        TravelGraph::new(&World {
            persons: Vec::new(),
            places: names
                .iter()
                .map(|name| Place {
                    name: name.to_string(),
                    aliases: Vec::new(),
                })
                .collect(),
            edges: doors
                .iter()
                .map(|(a, b, seconds)| Door {
                    line: 0,
                    a: a.to_string(),
                    b: b.to_string(),
                    door: String::new(),
                    seconds: *seconds,
                })
                .collect(),
            sights: Vec::new(),
            unparsed_flowchart_lines: 0,
        })
    }

    fn stay(place: &str, start: i64, end: i64, slack: i64, line: usize) -> Stay {
        Stay {
            person: "x".to_string(),
            place: place.to_string(),
            start: start * 60,
            end: end * 60,
            early: slack * 60,
            late: slack * 60,
            file: "t.md".to_string(),
            line,
        }
    }

    fn triangle() -> TravelGraph {
        graph(&[("a", "b", 300), ("b", "c", 300), ("a", "c", 300)])
    }

    #[test]
    fn three_statements_conflict_though_each_pair_fits() {
        let graph = triangle();
        let all = || vec![stay("a", 1200, 1257, 0, 1), stay("b", 1260, 1260, 5, 2), stay("c", 1263, 1290, 0, 3)];
        for skipped in 0..3 {
            let mut pair = all();
            pair.remove(skipped);
            assert!(solve(&pair, &graph).diagnostics.is_empty(), "pair without {skipped}");
        }
        let timing = solve(&all(), &graph);
        assert_eq!(timing.diagnostics.len(), 1);
        assert_eq!(timing.diagnostics[0].code, "time-infeasible");
        assert!(timing.diagnostics[0].message.contains("3 つ"), "{}", timing.diagnostics[0].message);
    }

    #[test]
    fn enough_time_is_feasible() {
        let stays = vec![stay("a", 1200, 1257, 0, 1), stay("b", 1260, 1260, 5, 2), stay("c", 1266, 1290, 0, 3)];
        assert!(solve(&stays, &triangle()).diagnostics.is_empty());
    }

    #[test]
    fn exact_times_agree_with_the_pairwise_check() {
        let graph = graph(&[("a", "b", 120), ("b", "c", 400), ("c", "d", 90), ("a", "d", 700)]);
        let places = ["a", "b", "c", "d"];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        let (mut feasible, mut infeasible) = (0, 0);
        for _ in 0..2000 {
            let count = 2 + next(4) as usize;
            let stays: Vec<Stay> = (0..count)
                .map(|line| {
                    let start = 1200 + next(60) as i64;
                    stay(places[next(4) as usize], start, start + next(15) as i64, 0, line)
                })
                .collect();
            let mut sorted: Vec<&Stay> = stays.iter().collect();
            sorted.sort_by_key(|stay| (stay.start, stay.end, stay.line));
            let mut conflict = false;
            for (index, first) in sorted.iter().enumerate() {
                for second in &sorted[index + 1..] {
                    if first.place == second.place {
                        continue;
                    }
                    let seconds = graph.shortest(&first.place, &second.place).unwrap().0 as i64;
                    conflict |= first.end + (seconds - MINUTE_ROUNDING_SLACK_SECONDS).max(0) > second.start;
                }
            }
            assert_eq!(!solve(&stays, &graph).diagnostics.is_empty(), conflict);
            match conflict {
                true => infeasible += 1,
                false => feasible += 1,
            }
        }
        assert!(feasible > 100 && infeasible > 100, "{feasible} {infeasible}");
    }
}
