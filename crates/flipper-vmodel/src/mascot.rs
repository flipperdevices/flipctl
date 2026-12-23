//! Basic's dolphin: when it speaks, how much of its line is typed, and its mouth.
//! Plain clock arithmetic in milliseconds, so the panel loop only maps it onto Slint.

/// What it says: a line, and a second one under it or "". Printable ASCII only.
pub const JOKES: &[(&str, &str)] = &[
    ("Send inodes!", ""),
    ("Shell yeah!", ""),
    ("67", ""),
    ("Follow the", "white flipper"),
    ("fsck yourself!", ""),
    ("RTFM", ""),
    ("IDDQD", ""),
    ("LGTM", ""),
];

const CHAR_MS: u64 = 70; // one typed character
const MOUTH_MS: u64 = 140; // mouth open, then shut, while typing
const HOLD_MS: u64 = 5000; // the finished line stays this long
const FIRST_MS: u64 = 300; // quiet after the screen opens, before the greeting
const HELLO: (&str, &str) = ("Hi!", "");
const QUIET_MS: (u64, u64) = (10000, 20000); // quiet between lines

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Quiet { until: u64 },
    Hello { since: u64 },
    Saying { joke: usize, since: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub shown: bool,
    pub line: &'static str,
    pub sub: &'static str,
    pub line_typed: &'static str,
    pub sub_typed: &'static str,
    pub mouth_open: bool,
}

pub struct Talk {
    state: State,
    last: usize,
    /// The rest of this round, said from the end: every joke once, shuffled.
    deck: Vec<usize>,
}

impl Talk {
    pub fn new(now: u64) -> Self {
        Talk { state: State::Hello { since: now + FIRST_MS }, last: usize::MAX, deck: Vec::new() }
    }

    /// The next joke: a round says each one once, and the next round does not
    /// open with the one this round ended on.
    fn next(&mut self, seed: u64) -> usize {
        if self.deck.is_empty() {
            self.deck = (0..JOKES.len()).collect();
            // xorshift64, enough to shuffle a handful of lines.
            let mut x = seed | 1;
            for i in (1..self.deck.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                self.deck.swap(i, (x % (i as u64 + 1)) as usize);
            }
            let n = self.deck.len();
            if n > 1 && self.deck[n - 1] == self.last {
                self.deck.swap(0, n - 1);
            }
        }
        let joke = self.deck.pop().unwrap_or(0);
        self.last = joke;
        joke
    }

    /// Closed by Back: quiet again. True when there was a bubble to close.
    pub fn close(&mut self, now: u64, seed: u64) -> bool {
        let open = match self.state {
            State::Saying { .. } => true,
            State::Hello { since } => {
                // A greeting not yet shown is dropped all the same.
                self.state = State::Quiet { until: now + quiet(seed) };
                return now >= since;
            }
            State::Quiet { .. } => false,
        };
        if open {
            self.state = State::Quiet { until: now + quiet(seed) };
        }
        open
    }

    pub fn tick(&mut self, now: u64, seed: u64) -> View {
        if let State::Quiet { until } = self.state {
            if now >= until {
                let joke = self.next(seed);
                self.state = State::Saying { joke, since: now };
            }
        }
        let quiet_view = View {
            shown: false,
            line: "",
            sub: "",
            line_typed: "",
            sub_typed: "",
            mouth_open: false,
        };
        let ((line, sub), since) = match self.state {
            State::Quiet { .. } => return quiet_view,
            State::Hello { since } if now < since => return quiet_view,
            State::Hello { since } => (HELLO, since),
            State::Saying { joke, since } => (JOKES[joke], since),
        };
        let total = (line.len() + sub.len()) as u64;
        let t = now - since;
        let typed = (t / CHAR_MS + 1).min(total) as usize;
        let typing = t < total * CHAR_MS;
        if !typing && t >= total * CHAR_MS + HOLD_MS {
            self.state = State::Quiet { until: now + quiet(seed) };
            return self.tick(now, seed);
        }
        View {
            shown: true,
            line,
            sub,
            line_typed: &line[..typed.min(line.len())],
            sub_typed: &sub[..typed.saturating_sub(line.len())],
            mouth_open: typing && (t / MOUTH_MS).is_multiple_of(2),
        }
    }
}

fn quiet(seed: u64) -> u64 {
    QUIET_MS.0 + seed % (QUIET_MS.1 - QUIET_MS.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_then_holds_then_goes_quiet() {
        let mut t = Talk::new(0);
        assert!(!t.tick(0, 0).shown);
        assert_eq!(t.tick(FIRST_MS, 0).line, "Hi!");
        let hi_done = FIRST_MS + 3 * CHAR_MS + HOLD_MS;
        assert!(!t.tick(hi_done, 0).shown);
        let v = t.tick(hi_done + QUIET_MS.1, 0);
        let (line, sub) = (v.line, v.sub);
        assert_eq!((v.line_typed, v.mouth_open), (&line[..1], true));
        let done = hi_done + QUIET_MS.1 + (line.len() + sub.len()) as u64 * CHAR_MS;
        let v = t.tick(done, 0);
        assert_eq!((v.line_typed, v.sub_typed, v.mouth_open), (line, sub, false));
        assert!(!t.tick(done + HOLD_MS, 0).shown);
    }

    #[test]
    fn back_closes_and_never_repeats() {
        let mut t = Talk::new(0);
        t.tick(FIRST_MS, 0);
        assert!(t.close(FIRST_MS + 10, 0)); // the greeting closes too
        assert!(!t.close(FIRST_MS + 20, 0));
        // The same seed twice would pick the same line; the second is moved on.
        let at = FIRST_MS + 10 + QUIET_MS.1;
        let first = t.tick(at, 0).line;
        assert!(t.close(at + 10, 0));
        let second = t.tick(at + 10 + QUIET_MS.1, 0).line;
        assert_ne!(first, second);
    }

    #[test]
    fn every_joke_once_before_any_again() {
        let n = JOKES.len();
        for seed in [0, 1, 7, 12345, u64::MAX] {
            let mut t = Talk::new(0);
            let said: Vec<usize> =
                (0..n * 4).map(|i| t.next(seed.wrapping_add(i as u64))).collect();
            for round in said.chunks(n) {
                let mut sorted = round.to_vec();
                sorted.sort();
                assert_eq!(sorted, (0..n).collect::<Vec<_>>(), "seed {seed}: {said:?}");
            }
            assert!(said.windows(2).all(|w| w[0] != w[1]), "seed {seed}: {said:?}");
        }
    }
}
