//! Which folder has an engine, and what is to be done about it: pure, so
//! that every order in which things can happen is tested without one.

/// What is to be done.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect<Folder, Engine, Wish> {
    /// Start an engine in the folder, for the wish.
    Start(Folder, Wish),
    /// Open what is wished for in the engine that runs there.
    Open(Folder, Engine, Wish),
    /// Stop the folder's engine.
    Stop(Folder, Engine),
    /// Say that nothing is opened any more.
    Refuse(Wish),
}

#[derive(Debug)]
enum Stage<Engine, Wish> {
    /// It starts for somebody. The others wait for it.
    Starting(Vec<Wish>),
    Runs {
        engine: Engine,
        /// How many chats are being opened in it, which no list has yet.
        opening: usize,
    },
    /// It stops. Whoever wants something there waits, because two engines
    /// of one folder would be in each other's way.
    Stopping(Vec<Wish>),
}

/// The folders that have an engine, or are about to.
#[derive(Debug)]
pub(super) struct Folders<Folder, Engine, Wish> {
    folders: Vec<(Folder, Stage<Engine, Wish>)>,
    /// Whether all of them stop for good.
    is_over: bool,
}

impl<Folder, Engine, Wish> Default for Folders<Folder, Engine, Wish> {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            is_over: false,
        }
    }
}

impl<Folder: Clone + PartialEq, Engine: Clone, Wish> Folders<Folder, Engine, Wish> {
    /// With these engines, which run already.
    pub(super) fn with(running: impl IntoIterator<Item = (Folder, Engine)>) -> Self {
        let runs = |engine| Stage::Runs { engine, opening: 0 };
        let running = running.into_iter();
        Self {
            folders: running.map(|(here, engine)| (here, runs(engine))).collect(),
            is_over: false,
        }
    }

    /// The engines that run, each with its folder. One that stops is not
    /// among them any more.
    pub(super) fn running(&self) -> Vec<(Folder, Engine)> {
        let running = self.folders.iter().filter_map(|(here, stage)| match stage {
            Stage::Runs { engine, .. } => Some((here.clone(), engine.clone())),
            Stage::Starting(_) | Stage::Stopping(_) => None,
        });
        running.collect()
    }

    /// Whether no engine is started any more.
    pub(super) const fn is_over(&self) -> bool {
        self.is_over
    }

    /// Whether all have stopped for good.
    pub(super) const fn has_ended(&self) -> bool {
        self.is_over && self.folders.is_empty()
    }

    /// Somebody wants a chat open in the folder `here`.
    pub(super) fn wanted(
        &mut self,
        here: Folder,
        wish: Wish,
    ) -> Option<Effect<Folder, Engine, Wish>> {
        if self.is_over {
            return Some(Effect::Refuse(wish));
        }
        match self.stage(&here) {
            Some(Stage::Runs { engine, opening }) => {
                *opening += 1;
                Some(Effect::Open(here, engine.clone(), wish))
            }
            Some(Stage::Starting(waiting) | Stage::Stopping(waiting)) => {
                waiting.push(wish);
                None
            }
            None => {
                self.folders
                    .push((here.clone(), Stage::Starting(Vec::new())));
                Some(Effect::Start(here, wish))
            }
        }
    }

    /// Somebody wants a chat in a new engine of the folder `here`, in the
    /// place of the one that runs there, if that `may` stop. One that is
    /// about to start is new enough. Gives the wish back when it may not.
    pub(super) fn wanted_anew(
        &mut self,
        here: Folder,
        wish: Wish,
        may: impl Fn(&Engine) -> bool,
    ) -> Result<Option<Effect<Folder, Engine, Wish>>, Wish> {
        let is_over = self.is_over;
        match self.stage(&here) {
            Some(stage @ Stage::Runs { .. }) if !is_over => {
                let Stage::Runs { engine, opening: 0 } = &*stage else {
                    return Err(wish);
                };
                if !may(engine) {
                    return Err(wish);
                }
                let engine = engine.clone();
                *stage = Stage::Stopping(vec![wish]);
                Ok(Some(Effect::Stop(here, engine)))
            }
            _ => Ok(self.wanted(here, wish)),
        }
    }

    /// The engine of `here` has started, or could not. Whoever it was started
    /// for is told by somebody else.
    pub(super) fn started(
        &mut self,
        here: &Folder,
        engine: Option<Engine>,
    ) -> Vec<Effect<Folder, Engine, Wish>> {
        let Some(at) = self.at(here) else {
            return Vec::new();
        };
        let stage = &mut self.folders[at].1;
        let Stage::Starting(waiting) = stage else {
            return Vec::new();
        };
        let waiting = std::mem::take(waiting);
        let Some(engine) = engine else {
            return self.starts_for_the_next(at, waiting);
        };
        if self.is_over {
            *stage = Stage::Stopping(Vec::new());
            return vec![Effect::Stop(here.clone(), engine)];
        }
        *stage = Stage::Runs {
            engine: engine.clone(),
            opening: waiting.len(),
        };
        let open = |wish| Effect::Open(here.clone(), engine.clone(), wish);
        waiting.into_iter().map(open).collect()
    }

    /// Something that was to be opened in the engine of `here` is open, or
    /// could not be.
    pub(super) fn opened(&mut self, here: &Folder) {
        if let Some(Stage::Runs { opening, .. }) = self.stage(here) {
            *opening = opening.saturating_sub(1);
        }
    }

    /// Stops the engines that nothing is in and nothing is being opened in.
    pub(super) fn stop_idle(
        &mut self,
        is_used: impl Fn(&Engine) -> bool,
    ) -> Vec<Effect<Folder, Engine, Wish>> {
        self.stop_those(|engine, opening| opening == 0 && !is_used(engine))
    }

    /// The engine of `here` has stopped.
    pub(super) fn stopped(&mut self, here: &Folder) -> Vec<Effect<Folder, Engine, Wish>> {
        let Some(at) = self.at(here) else {
            return Vec::new();
        };
        let Stage::Stopping(waiting) = &mut self.folders[at].1 else {
            return Vec::new();
        };
        let waiting = std::mem::take(waiting);
        self.starts_for_the_next(at, waiting)
    }

    /// All of them stop, and none is started any more.
    pub(super) fn end(&mut self) -> Vec<Effect<Folder, Engine, Wish>> {
        self.is_over = true;
        let waiting = self.folders.iter_mut().flat_map(|(_, stage)| match stage {
            Stage::Starting(waiting) | Stage::Stopping(waiting) => std::mem::take(waiting),
            Stage::Runs { .. } => Vec::new(),
        });
        let mut effects: Vec<_> = waiting.map(Effect::Refuse).collect();
        effects.extend(self.stop_those(|_, _| true));
        effects
    }

    /// Starts an engine for the first of those who are `waiting`, or forgets
    /// the folder at `at` when nobody is.
    fn starts_for_the_next(
        &mut self,
        at: usize,
        waiting: Vec<Wish>,
    ) -> Vec<Effect<Folder, Engine, Wish>> {
        let mut waiting = waiting.into_iter();
        let Some(next) = waiting.next() else {
            self.folders.remove(at);
            return Vec::new();
        };
        let (here, stage) = &mut self.folders[at];
        *stage = Stage::Starting(waiting.collect());
        vec![Effect::Start(here.clone(), next)]
    }

    fn stop_those(
        &mut self,
        stops: impl Fn(&Engine, usize) -> bool,
    ) -> Vec<Effect<Folder, Engine, Wish>> {
        let mut effects = Vec::new();
        for (here, stage) in &mut self.folders {
            if let Stage::Runs { engine, opening } = stage
                && stops(engine, *opening)
            {
                effects.push(Effect::Stop(here.clone(), engine.clone()));
                *stage = Stage::Stopping(Vec::new());
            }
        }
        effects
    }

    fn at(&self, here: &Folder) -> Option<usize> {
        self.folders.iter().position(|(there, _)| there == here)
    }

    fn stage(&mut self, here: &Folder) -> Option<&mut Stage<Engine, Wish>> {
        let mut folders = self.folders.iter_mut();
        Some(&mut folders.find(|(there, _)| there == here)?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Of = Folders<&'static str, u8, char>;

    const fn used(_: &u8) -> bool {
        true
    }

    const fn idle(_: &u8) -> bool {
        false
    }

    /// One engine, 1, that runs in `site`.
    fn site_runs() -> Of {
        let mut folders = Of::default();
        assert_eq!(
            folders.wanted("site", 'a'),
            Some(Effect::Start("site", 'a'))
        );
        assert_eq!(folders.started(&"site", Some(1)), []);
        folders
    }

    #[test]
    fn each_folder_has_an_engine_of_its_own() {
        let mut folders = site_runs();
        assert_eq!(folders.wanted("app", 'b'), Some(Effect::Start("app", 'b')));
        assert_eq!(
            folders.wanted("site", 'c'),
            Some(Effect::Open("site", 1, 'c'))
        );
        assert_eq!(folders.started(&"app", Some(2)), []);
        assert_eq!(folders.running(), [("site", 1), ("app", 2)]);
    }

    #[test]
    fn who_wants_a_folder_that_starts_waits_for_its_engine() {
        let mut folders = Of::default();
        folders.wanted("site", 'a');
        assert_eq!(folders.wanted("site", 'b'), None);
        assert_eq!(folders.wanted("site", 'c'), None);
        assert_eq!(folders.running(), []);
        assert_eq!(
            folders.started(&"site", Some(1)),
            [Effect::Open("site", 1, 'b'), Effect::Open("site", 1, 'c')]
        );
        // Both are on their way, so it does not stop between them.
        folders.opened(&"site");
        assert_eq!(folders.stop_idle(idle), []);
        folders.opened(&"site");
        assert_eq!(folders.stop_idle(idle), [Effect::Stop("site", 1)]);
    }

    #[test]
    fn a_start_that_fails_is_tried_again_for_the_next_who_waits() {
        let mut folders = site_runs();
        folders.wanted("app", 'b');
        folders.wanted("app", 'c');
        folders.wanted("app", 'd');
        assert_eq!(folders.started(&"app", None), [Effect::Start("app", 'c')]);
        assert_eq!(
            folders.started(&"app", Some(2)),
            [Effect::Open("app", 2, 'd')]
        );

        folders.wanted("docs", 'e');
        assert_eq!(folders.started(&"docs", None), []);
        assert_eq!(folders.running(), [("site", 1), ("app", 2)]);
        // It is as if nobody had wanted it.
        assert_eq!(
            folders.wanted("docs", 'f'),
            Some(Effect::Start("docs", 'f'))
        );
    }

    #[test]
    fn one_that_is_used_goes_on() {
        let mut folders = site_runs();
        folders.wanted("app", 'b');
        folders.started(&"app", Some(2));
        assert_eq!(folders.stop_idle(used), []);
        assert_eq!(
            folders.stop_idle(|engine| *engine == 2),
            [Effect::Stop("site", 1)]
        );
        assert_eq!(folders.running(), [("app", 2)]);
        assert_eq!(folders.stop_idle(|engine| *engine == 2), []);
    }

    #[test]
    fn a_folder_whose_engine_stops_has_the_next_one_after_it() {
        let mut folders = site_runs();
        folders.stop_idle(idle);
        assert_eq!(folders.wanted("site", 'b'), None);
        assert_eq!(folders.wanted("site", 'c'), None);
        assert_eq!(folders.stopped(&"site"), [Effect::Start("site", 'b')]);
        assert_eq!(
            folders.started(&"site", Some(2)),
            [Effect::Open("site", 2, 'c')]
        );

        folders.opened(&"site");
        folders.stop_idle(idle);
        assert_eq!(folders.stopped(&"site"), []);
        assert!(!folders.has_ended(), "another can still be wanted");
    }

    #[test]
    fn an_engine_makes_place_for_another_one_when_it_may() {
        let mut folders = site_runs();
        assert_eq!(folders.wanted_anew("site", 'b', idle), Err('b'));
        assert_eq!(folders.running(), [("site", 1)]);

        // Something is on its way into it, which nobody could ask.
        folders.wanted("site", 'c');
        assert_eq!(folders.wanted_anew("site", 'd', used), Err('d'));
        folders.opened(&"site");

        assert_eq!(
            folders.wanted_anew("site", 'e', used),
            Ok(Some(Effect::Stop("site", 1)))
        );
        assert_eq!(folders.running(), []);
        assert_eq!(folders.wanted("site", 'f'), None);
        assert_eq!(folders.wanted_anew("site", 'g', used), Ok(None));
        assert_eq!(folders.stopped(&"site"), [Effect::Start("site", 'e')]);
        assert_eq!(
            folders.started(&"site", Some(2)),
            [Effect::Open("site", 2, 'f'), Effect::Open("site", 2, 'g')]
        );
    }

    #[test]
    fn a_folder_without_an_engine_has_a_new_one_anyhow() {
        let mut folders = site_runs();
        assert_eq!(
            folders.wanted_anew("app", 'b', idle),
            Ok(Some(Effect::Start("app", 'b')))
        );
        folders.end();
        assert_eq!(
            folders.wanted_anew("docs", 'c', used),
            Ok(Some(Effect::Refuse('c')))
        );
    }

    #[test]
    fn at_the_end_all_stop_also_one_that_was_starting() {
        let mut folders = site_runs();
        folders.wanted("site", 'b');
        folders.wanted("app", 'c');
        folders.wanted("app", 'd');
        assert_eq!(
            folders.end(),
            [Effect::Refuse('d'), Effect::Stop("site", 1)]
        );
        assert!(folders.is_over());
        assert_eq!(folders.wanted("docs", 'e'), Some(Effect::Refuse('e')));
        folders.opened(&"site");
        assert_eq!(folders.stopped(&"site"), []);
        assert!(!folders.has_ended());
        assert_eq!(folders.started(&"app", Some(2)), [Effect::Stop("app", 2)]);
        assert_eq!(folders.running(), []);
        assert_eq!(folders.stopped(&"app"), []);
        assert!(folders.has_ended());
    }

    #[test]
    fn a_start_that_fails_at_the_end_is_not_waited_for() {
        let mut folders = Of::default();
        folders.wanted("site", 'a');
        assert_eq!(folders.end(), []);
        assert!(!folders.has_ended());
        assert_eq!(folders.started(&"site", None), []);
        assert!(folders.has_ended());
    }

    #[test]
    fn an_owner_that_is_started_again_goes_on_with_those_that_run() {
        let mut folders = Of::with(site_runs().running());
        // What was being opened before is not known here.
        folders.opened(&"site");
        assert_eq!(
            folders.wanted("site", 'b'),
            Some(Effect::Open("site", 1, 'b'))
        );
        assert_eq!(folders.stop_idle(idle), []);
    }
}
