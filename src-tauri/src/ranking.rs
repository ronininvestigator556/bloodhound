//! Coverage by Bloc, and the order of the home list.
//!
//! The home list is ranked on how many Blocs cover a Story, not on how many
//! Articles it has, because some Blocs have many more Sources than others.

use crate::sources::{BLOCS, SourceList};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::HashSet;

/// Who covers a Story.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Coverage {
    /// Sources per Bloc, in the fixed order of [`BLOCS`]. Zero is a Silent Bloc.
    pub sources_by_bloc: Vec<usize>,
    /// How many Wires have an Article in the Story.
    pub wires: usize,
    /// How many Blocs have at least one Source in the Story. Wires are not a Bloc.
    pub bloc_count: usize,
    /// How many Sources have an Article in the Story, Wires included.
    pub source_count: usize,
}

/// Works out a Story's coverage from the Source each of its Articles counts
/// for. Wire copy counts for the Wire, not for the Source that carried it, so
/// pass the Wire's id for those Articles.
pub fn coverage<'a>(counted_sources: impl IntoIterator<Item = &'a str>, sources: &SourceList) -> Coverage {
    let distinct: HashSet<&str> = counted_sources.into_iter().collect();
    let mut sources_by_bloc = vec![0; BLOCS.len()];
    let mut wires = 0;
    for id in &distinct {
        let Some(source) = sources.get(id) else { continue };
        if source.is_wire() {
            wires += 1;
        } else if let Some(position) = BLOCS.iter().position(|bloc| bloc.id == source.bloc) {
            sources_by_bloc[position] += 1;
        }
    }
    let bloc_count = sources_by_bloc.iter().filter(|&&count| count > 0).count();
    let source_count = sources_by_bloc.iter().sum::<usize>() + wires;
    Coverage { sources_by_bloc, wires, bloc_count, source_count }
}

/// What the home list needs to know about a Story to rank it.
pub trait Ranked {
    fn coverage(&self) -> &Coverage;
    /// When the Story's latest Article was published.
    fn latest_at(&self) -> i64;
}

/// Sorts Stories into home list order: most Blocs first, then most Sources,
/// then most recent.
pub fn rank<T: Ranked>(stories: &mut [T]) {
    stories.sort_by_key(|story| {
        let coverage = story.coverage();
        (Reverse(coverage.bloc_count), Reverse(coverage.source_count), Reverse(story.latest_at()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Story {
        name: &'static str,
        coverage: Coverage,
        latest_at: i64,
    }

    impl Ranked for Story {
        fn coverage(&self) -> &Coverage {
            &self.coverage
        }
        fn latest_at(&self) -> i64 {
            self.latest_at
        }
    }

    fn sources() -> SourceList {
        SourceList::bundled().unwrap()
    }

    fn story(name: &'static str, counted_sources: &[&str], latest_at: i64) -> Story {
        Story { name, coverage: coverage(counted_sources.iter().copied(), &sources()), latest_at }
    }

    fn order(mut stories: Vec<Story>) -> Vec<&'static str> {
        rank(&mut stories);
        stories.iter().map(|story| story.name).collect()
    }

    #[test]
    fn coverage_counts_each_source_once_however_many_articles_it_has() {
        let coverage = coverage(["bbc", "bbc", "bbc", "tass"], &sources());
        assert_eq!(coverage.source_count, 2);
        assert_eq!(coverage.bloc_count, 2);
    }

    #[test]
    fn coverage_places_sources_under_their_blocs_in_the_fixed_order() {
        let coverage = coverage(["bbc", "guardian", "tass", "nyt"], &sources());
        // United States, Europe, Russia, then nine Silent Blocs.
        assert_eq!(coverage.sources_by_bloc, vec![1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn wires_are_counted_as_sources_but_not_as_a_bloc() {
        let coverage = coverage(["reuters", "ap", "bbc"], &sources());
        assert_eq!(coverage.wires, 2);
        assert_eq!(coverage.bloc_count, 1);
        assert_eq!(coverage.source_count, 3);
    }

    #[test]
    fn wire_copy_carried_by_many_sources_is_one_voice() {
        // Three Sources ran the same Reuters piece: each Article counts for Reuters.
        let coverage = coverage(["reuters", "reuters", "reuters"], &sources());
        assert_eq!(coverage.source_count, 1);
        assert_eq!(coverage.bloc_count, 0);
    }

    #[test]
    fn more_blocs_outranks_more_sources() {
        let ranked = order(vec![
            story("three sources, one bloc", &["bbc", "guardian", "dw"], 100),
            story("two sources, two blocs", &["bbc", "tass"], 100),
        ]);
        assert_eq!(ranked, ["two sources, two blocs", "three sources, one bloc"]);
    }

    #[test]
    fn with_blocs_equal_more_sources_ranks_first() {
        let ranked = order(vec![
            story("two sources", &["bbc", "tass"], 100),
            story("three sources", &["bbc", "guardian", "tass"], 100),
        ]);
        assert_eq!(ranked, ["three sources", "two sources"]);
    }

    #[test]
    fn with_blocs_and_sources_equal_the_most_recent_ranks_first() {
        let ranked = order(vec![
            story("older", &["bbc", "tass"], 100),
            story("newer", &["guardian", "rt"], 200),
        ]);
        assert_eq!(ranked, ["newer", "older"]);
    }

    #[test]
    fn many_articles_from_one_bloc_do_not_outrank_wider_coverage() {
        let ranked = order(vec![
            story("heavily covered in one bloc", &["bbc", "bbc", "bbc", "guardian", "guardian", "dw"], 300),
            story("covered across three blocs", &["nyt", "tass", "irna"], 100),
        ]);
        assert_eq!(ranked[0], "covered across three blocs");
    }
}
