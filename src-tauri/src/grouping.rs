//! Grouping Articles into Stories.
//!
//! Each Article is turned into a vector by the embedding model (see
//! `embed.rs`); Articles about the same event land close together. Articles
//! are placed one at a time, oldest first: an Article joins the open Story it
//! is most like, if it is like enough, and otherwise starts a new Story.
//!
//! A Story is open until it has gone [`Rules::open_secs`] without a new
//! Article. After that a similar Article starts a new Story: a later
//! development is a new Story, not more of the old one.

/// The numbers that decide how Articles group. Change them only against real
/// news; see `examples/grouping_report.rs`.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    /// How like a one-Article Story a new Article must be to join it, from 0
    /// (unrelated) to 1 (identical). For a larger Story the bar is higher;
    /// see `within`.
    pub join_at: f32,
    /// As well as being like the average, the Article must be at least this
    /// like some one Article already in the Story. This stops a broad Story
    /// (many Articles on one long-running subject) from pulling in an Article
    /// that is near its average but matches nothing in it.
    pub nearest_at: f32,
    /// Two open Stories at least this alike are one Story that started in
    /// two places, and are merged. Stated for one-Article Stories, like
    /// `join_at`, and raised for larger ones.
    pub merge_at: f32,
    /// How alike two Articles about the same event typically are. A Story's
    /// average Article is steadier than any one Article, so everything about
    /// the event is more like the average the more Articles it is made of,
    /// and so is everything merely related. The bars above are raised by
    /// that expected gain, which keeps a much-covered subject, such as a war,
    /// from swallowing each new event in it.
    pub within: f32,
    /// How long a Story stays open after its latest Article, in seconds.
    pub open_secs: i64,
}

impl Default for Rules {
    fn default() -> Self {
        Self { join_at: 0.72, nearest_at: 0.76, merge_at: 0.74, within: 0.80, open_secs: 48 * 3600 }
    }
}

impl Rules {
    /// How much more alike an Article of the same event is expected to be to
    /// the average of `len` Articles than to one of them: 1 for a single
    /// Article, rising towards `1 / sqrt(within)`.
    fn steadiness(&self, len: usize) -> f32 {
        let len = len.max(1) as f32;
        (len / (1.0 + (len - 1.0) * self.within)).sqrt()
    }
}

/// A Story that may still take Articles.
#[derive(Debug, Clone)]
pub struct OpenStory {
    pub id: i64,
    pub first_at: i64,
    pub last_at: i64,
    members: Vec<Vec<f32>>,
    sum: Vec<f32>,
}

impl OpenStory {
    pub fn new(id: i64) -> Self {
        Self { id, first_at: i64::MAX, last_at: i64::MIN, members: Vec::new(), sum: Vec::new() }
    }

    pub fn add(&mut self, vector: &[f32], published_at: i64) {
        let vector = unit(vector);
        if self.sum.is_empty() {
            self.sum = vec![0.0; vector.len()];
        }
        for (total, value) in self.sum.iter_mut().zip(&vector) {
            *total += value;
        }
        self.members.push(vector);
        self.first_at = self.first_at.min(published_at);
        self.last_at = self.last_at.max(published_at);
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// How like the Story's average Article `vector` is.
    pub fn likeness(&self, vector: &[f32]) -> f32 {
        cosine(&self.sum, vector)
    }

    /// How like the Story's most similar single Article `vector` is.
    pub fn nearest(&self, vector: &[f32]) -> f32 {
        self.members.iter().map(|member| cosine(member, vector)).fold(f32::MIN, f32::max)
    }

    /// The position, among the Articles added, of the one most like the
    /// Story's average; `candidates` limits the choice to those positions.
    pub fn most_typical(&self, candidates: impl Iterator<Item = usize>) -> Option<usize> {
        candidates
            .filter(|&position| position < self.members.len())
            .max_by(|&a, &b| self.likeness(&self.members[a]).total_cmp(&self.likeness(&self.members[b])))
    }

    /// Takes in every Article of `other`.
    fn absorb(&mut self, other: OpenStory) {
        if self.sum.is_empty() {
            self.sum = vec![0.0; other.sum.len()];
        }
        for (total, value) in self.sum.iter_mut().zip(&other.sum) {
            *total += value;
        }
        self.members.extend(other.members);
        self.first_at = self.first_at.min(other.first_at);
        self.last_at = self.last_at.max(other.last_at);
    }

    fn overlaps(&self, other: &OpenStory, open_secs: i64) -> bool {
        self.first_at <= other.last_at + open_secs && other.first_at <= self.last_at + open_secs
    }

    fn is_open_at(&self, published_at: i64, open_secs: i64) -> bool {
        // An Article can arrive out of order, so the window runs both ways.
        published_at <= self.last_at + open_secs && published_at >= self.first_at - open_secs
    }
}

/// Places Articles into Stories.
#[derive(Debug)]
pub struct Grouper {
    rules: Rules,
    stories: Vec<OpenStory>,
}

impl Grouper {
    pub fn new(rules: Rules, stories: Vec<OpenStory>) -> Self {
        Self { rules, stories }
    }

    /// The Story this Article belongs in, or `None` if it should start one.
    pub fn place(&self, vector: &[f32], published_at: i64) -> Option<i64> {
        self.stories
            .iter()
            .filter(|story| !story.is_empty() && story.is_open_at(published_at, self.rules.open_secs))
            .map(|story| (story, story.likeness(vector)))
            .filter(|(story, likeness)| {
                *likeness >= self.rules.join_at * self.rules.steadiness(story.len())
                    && story.nearest(vector) >= self.rules.nearest_at
            })
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(story, _)| story.id)
    }

    /// Records that the Article was put in `story_id`, which may be new.
    pub fn add(&mut self, story_id: i64, vector: &[f32], published_at: i64) {
        match self.stories.iter_mut().find(|story| story.id == story_id) {
            Some(story) => story.add(vector, published_at),
            None => {
                let mut story = OpenStory::new(story_id);
                story.add(vector, published_at);
                self.stories.push(story);
            }
        }
    }

    /// Merges open Stories that have grown alike (see [`Rules::merge_at`]),
    /// the most alike pair first. The smaller Story is absorbed into the
    /// larger; of two the same size, the newer into the older. Returns each
    /// merge as (absorbed, into), in the order they happened.
    ///
    /// The absorbed Story's Articles are appended to the other's, in order,
    /// so positions used with [`OpenStory::most_typical`] stay meaningful.
    pub fn merge_alike(&mut self) -> Vec<(i64, i64)> {
        // Merging shifts a Story's average a little, so pairs just under the
        // lowest bar are kept as candidates and checked again when their turn
        // comes, against the bar for their sizes then.
        const SLACK: f32 = 0.05;
        let mut candidates = Vec::new();
        for (index, a) in self.stories.iter().enumerate() {
            for b in &self.stories[index + 1..] {
                if a.is_empty() || b.is_empty() || !a.overlaps(b, self.rules.open_secs) {
                    continue;
                }
                let likeness = cosine(&a.sum, &b.sum);
                if likeness >= self.rules.merge_at - SLACK {
                    candidates.push((likeness, a.id, b.id));
                }
            }
        }
        candidates.sort_by(|x, y| y.0.total_cmp(&x.0));

        let mut merges = Vec::new();
        let mut now_in: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        let current = |now_in: &std::collections::HashMap<i64, i64>, mut id: i64| {
            while let Some(&next) = now_in.get(&id) {
                id = next;
            }
            id
        };
        for (_, a, b) in candidates {
            let (a, b) = (current(&now_in, a), current(&now_in, b));
            if a == b {
                continue;
            }
            let (Some(story_a), Some(story_b)) = (self.story(a), self.story(b)) else { continue };
            let bar = self.rules.merge_at * self.rules.steadiness(story_a.len()) * self.rules.steadiness(story_b.len());
            if cosine(&story_a.sum, &story_b.sum) < bar {
                continue;
            }
            let a_absorbs = (story_a.len(), std::cmp::Reverse(a)) > (story_b.len(), std::cmp::Reverse(b));
            let (into, absorbed) = if a_absorbs { (a, b) } else { (b, a) };
            let position = self.stories.iter().position(|story| story.id == absorbed).expect("looked up above");
            let gone = self.stories.remove(position);
            self.stories.iter_mut().find(|story| story.id == into).expect("looked up above").absorb(gone);
            now_in.insert(absorbed, into);
            merges.push((absorbed, into));
        }
        merges
    }

    pub fn story(&self, story_id: i64) -> Option<&OpenStory> {
        self.stories.iter().find(|story| story.id == story_id)
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let length = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let scale = length(a) * length(b);
    if scale == 0.0 { 0.0 } else { dot / scale }
}

fn unit(vector: &[f32]) -> Vec<f32> {
    let length = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length == 0.0 { vector.to_vec() } else { vector.iter().map(|x| x / length).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    // Stand-ins for what the model produces: each event points its own way,
    // and Articles about one event differ a little.
    const STRIKE_ON_KYIV: [f32; 3] = [1.0, 0.0, 0.0];
    const STRIKE_ON_KYIV_RETOLD: [f32; 3] = [0.95, 0.2, 0.0];
    const RATE_RISE_IN_INDIA: [f32; 3] = [0.0, 1.0, 0.0];
    const RATE_RISE_IN_INDIA_RETOLD: [f32; 3] = [0.1, 0.97, 0.1];

    fn rules() -> Rules {
        // `within: 1.0` keeps every bar the same whatever a Story's size.
        Rules { join_at: 0.8, nearest_at: 0.8, merge_at: 0.9, within: 1.0, open_secs: 48 * HOUR }
    }

    /// Places each Article in turn, as the app does, and returns the Story
    /// each one ended up in.
    fn group(articles: &[([f32; 3], i64)]) -> Vec<i64> {
        let mut grouper = Grouper::new(rules(), Vec::new());
        let mut next_story = 1;
        articles
            .iter()
            .map(|(vector, at)| {
                let story = grouper.place(vector, *at).unwrap_or_else(|| {
                    next_story += 1;
                    next_story - 1
                });
                grouper.add(story, vector, *at);
                story
            })
            .collect()
    }

    #[test]
    fn articles_about_the_same_event_share_a_story() {
        let stories = group(&[(STRIKE_ON_KYIV, 0), (STRIKE_ON_KYIV_RETOLD, HOUR)]);
        assert_eq!(stories[0], stories[1]);
    }

    #[test]
    fn articles_about_different_events_get_different_stories() {
        let stories = group(&[(STRIKE_ON_KYIV, 0), (RATE_RISE_IN_INDIA, HOUR)]);
        assert_ne!(stories[0], stories[1]);
    }

    #[test]
    fn an_article_joins_the_story_it_is_most_like() {
        let stories = group(&[
            (STRIKE_ON_KYIV, 0),
            (RATE_RISE_IN_INDIA, HOUR),
            (RATE_RISE_IN_INDIA_RETOLD, 2 * HOUR),
            (STRIKE_ON_KYIV_RETOLD, 3 * HOUR),
        ]);
        assert_eq!(stories[2], stories[1]);
        assert_eq!(stories[3], stories[0]);
    }

    #[test]
    fn a_story_closes_after_two_days_without_a_new_article() {
        let stories = group(&[(STRIKE_ON_KYIV, 0), (STRIKE_ON_KYIV_RETOLD, 49 * HOUR)]);
        assert_ne!(stories[0], stories[1], "a later development is a new Story");
    }

    #[test]
    fn each_new_article_keeps_a_story_open_for_two_more_days() {
        let stories = group(&[
            (STRIKE_ON_KYIV, 0),
            (STRIKE_ON_KYIV_RETOLD, 40 * HOUR),
            (STRIKE_ON_KYIV, 80 * HOUR),
        ]);
        assert_eq!(stories[0], stories[2]);
    }

    #[test]
    fn an_article_that_arrives_out_of_order_still_joins_its_story() {
        let stories = group(&[(STRIKE_ON_KYIV, 10 * HOUR), (STRIKE_ON_KYIV_RETOLD, 2 * HOUR)]);
        assert_eq!(stories[0], stories[1]);
    }

    #[test]
    fn an_article_near_a_storys_average_but_unlike_every_article_in_it_stays_out() {
        // Two Articles that point different ways average out to something
        // close to a third Article that resembles neither.
        let left = [1.0, 0.0, 0.0];
        let right = [0.0, 1.0, 0.0];
        let between = [0.7, 0.7, 0.0];
        let mut story = OpenStory::new(1);
        story.add(&left, 0);
        story.add(&right, 0);
        assert!(story.likeness(&between) > 0.95);

        let grouper = Grouper::new(rules(), vec![story]);
        assert_eq!(grouper.place(&between, HOUR), None);
    }

    fn story(id: i64, vectors: &[[f32; 3]], at: i64) -> OpenStory {
        let mut story = OpenStory::new(id);
        for vector in vectors {
            story.add(vector, at);
        }
        story
    }

    #[test]
    fn two_stories_that_have_grown_alike_are_merged_into_the_larger() {
        // One event that started as two Stories: each began from a different
        // angle, and their averages have since met.
        let larger = story(1, &[[1.0, 0.0, 0.0], [0.8, 0.6, 0.0], [0.9, 0.4, 0.0]], 0);
        let smaller = story(2, &[[0.7, 0.7, 0.0], [0.95, 0.3, 0.0]], HOUR);
        let unrelated = story(3, &[RATE_RISE_IN_INDIA, RATE_RISE_IN_INDIA_RETOLD], HOUR);
        let mut grouper = Grouper::new(rules(), vec![smaller, larger, unrelated]);

        assert_eq!(grouper.merge_alike(), vec![(2, 1)]);
        assert_eq!(grouper.story(1).unwrap().len(), 5);
        assert!(grouper.story(2).is_none());
        assert_eq!(grouper.story(3).unwrap().len(), 2);
    }

    #[test]
    fn of_two_stories_the_same_size_the_newer_is_merged_into_the_older() {
        let older = story(4, &[STRIKE_ON_KYIV], 0);
        let newer = story(9, &[STRIKE_ON_KYIV], HOUR);
        let mut grouper = Grouper::new(rules(), vec![newer, older]);
        assert_eq!(grouper.merge_alike(), vec![(9, 4)]);
    }

    #[test]
    fn stories_that_are_merely_related_are_not_merged() {
        let strike = story(1, &[STRIKE_ON_KYIV, STRIKE_ON_KYIV_RETOLD], 0);
        let related = story(2, &[[0.7, 0.7, 0.0]], HOUR);
        let mut grouper = Grouper::new(rules(), vec![strike, related]);
        assert_eq!(grouper.merge_alike(), vec![]);
    }

    #[test]
    fn a_closed_story_is_not_merged_with_a_later_one_however_alike() {
        let closed = story(1, &[STRIKE_ON_KYIV], 0);
        let later = story(2, &[STRIKE_ON_KYIV], 60 * HOUR);
        let mut grouper = Grouper::new(rules(), vec![closed, later]);
        assert_eq!(grouper.merge_alike(), vec![]);
    }

    #[test]
    fn a_chain_of_merges_ends_in_one_story() {
        let a = story(1, &[STRIKE_ON_KYIV, STRIKE_ON_KYIV], 0);
        let b = story(2, &[STRIKE_ON_KYIV_RETOLD], HOUR);
        let c = story(3, &[STRIKE_ON_KYIV], 2 * HOUR);
        let mut grouper = Grouper::new(rules(), vec![a, b, c]);
        let merges = grouper.merge_alike();
        assert_eq!(merges.len(), 2);
        assert!(merges.iter().all(|&(_, into)| into == 1));
        assert_eq!(grouper.story(1).unwrap().len(), 4);
    }

    #[test]
    fn the_bar_to_join_rises_as_a_story_grows() {
        // Four Articles that point slightly different ways, and a fifth that
        // is 0.81 like their average: enough to join a one-Article Story,
        // not enough for a Story of four whose Articles are 0.9 alike.
        let rules = Rules { join_at: 0.8, nearest_at: 0.0, merge_at: 2.0, within: 0.9, open_secs: 48 * HOUR };
        assert!((rules.steadiness(1) - 1.0).abs() < 1e-6);
        assert!(rules.steadiness(4) > rules.steadiness(2));
        assert!(rules.steadiness(1000) < 1.0 / 0.9f32.sqrt() + 1e-3);

        let related = [0.81f32, (1.0f32 - 0.81 * 0.81).sqrt(), 0.0];
        let alone = Grouper::new(rules, vec![story(1, &[[1.0, 0.0, 0.0]], 0)]);
        assert_eq!(alone.place(&related, HOUR), Some(1));
        let grown = Grouper::new(rules, vec![story(1, &[[1.0, 0.0, 0.0]; 4], 0)]);
        assert_eq!(grown.place(&related, HOUR), None);
    }

    #[test]
    fn the_most_typical_article_is_the_one_nearest_the_average() {
        let mut story = OpenStory::new(1);
        story.add(&[1.0, 0.0, 0.0], 0);
        story.add(&[0.9, 0.3, 0.0], 0);
        story.add(&[0.6, 0.8, 0.0], 0);
        assert_eq!(story.most_typical(0..3), Some(1));
        assert_eq!(story.most_typical([0, 2].into_iter()), Some(0));
    }
}
