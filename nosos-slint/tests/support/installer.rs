// SPDX-License-Identifier: MPL-2.0
//! Test-only installer for deterministic handoff delays, errors and restarts.
//! Use the real Kit peer protocol and Nosos host without launching platform setup.
use maktab_kit::update::{
    peers::{self, Handoff, Initiator, Progress, Request, Stopped},
    Lang, StagedUpdate, StatusState, UpdateConfig, UpdateHost, UpdatePhase as Phase, UpdateView,
};
use nosos_slint::{
    update::{Action, Driver, EditorHost},
    EditorController, EditorWindow,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

pub trait UpdateBackend: Send + Sync + 'static {
    fn staged(&self) -> StagedUpdate;
    fn install(
        &self,
        initiator: &Initiator,
        staged: &StagedUpdate,
        lang: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped>;
    fn handoff_replaces_in_place(&self) -> bool {
        false
    }
}

pub trait Attach {
    fn attach_with_updater(
        self,
        ui: &EditorWindow,
        config: UpdateConfig,
        installed: bool,
        backend: Arc<dyn UpdateBackend>,
    ) -> Rc<RefCell<EditorController>>;
}

impl Attach for EditorController {
    fn attach_with_updater(
        self,
        ui: &EditorWindow,
        config: UpdateConfig,
        installed: bool,
        backend: Arc<dyn UpdateBackend>,
    ) -> Rc<RefCell<EditorController>> {
        self.attach_with_update_driver(ui, config, installed, move |config, _, host| {
            Ok(script(config, host, backend))
        })
    }
}

enum Event {
    Step(Progress),
    Finished(Box<Result<Handoff<()>, Stopped>>),
}

fn show(host: &EditorHost, phase: Phase, message: String, version: String) {
    let installing = matches!(phase, Phase::Waiting | Phase::Closing);
    host.render(UpdateView {
        phase,
        message,
        version,
        busy: installing,
        installing,
        can_cancel: phase == Phase::Waiting,
    });
}

fn script(config: UpdateConfig, host: EditorHost, backend: Arc<dyn UpdateBackend>) -> Driver {
    let (tx, rx) = mpsc::channel();
    let active = Rc::new(Cell::new(false));
    let replaced = Rc::new(Cell::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let window = {
        let host = host.clone();
        Rc::new(peers::Window::register(
            &config,
            move |request| match request {
                Request::Prepare(answer) => host.prepare(answer),
                Request::Release => host.release(),
                Request::Close => host.exit(),
            },
        ))
    };
    let timer = slint::Timer::default();
    {
        let host = host.clone();
        let config = config.clone();
        let active = active.clone();
        let replaced = replaced.clone();
        let window = window.clone();
        let in_place = backend.handoff_replaces_in_place();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(10),
            move || {
                window.poll();
                for event in rx.try_iter() {
                    match event {
                        Event::Step(step) => {
                            let phase = if step == Progress::Installing {
                                Phase::Closing
                            } else {
                                Phase::Waiting
                            };
                            show(
                                &host,
                                phase,
                                step.message(&config, host.language()),
                                String::new(),
                            );
                        }
                        Event::Finished(result) => match *result {
                            Ok(handoff) => {
                                handoff.accepted();
                                host.exit();
                            }
                            Err(why) => {
                                window.poll();
                                active.set(false);
                                let phase = match &why {
                                    Stopped::Failed(
                                        maktab_kit::update::UpdateError::LaunchFailed(_),
                                    ) if in_place => {
                                        replaced.set(true);
                                        Phase::RelaunchFailed
                                    }
                                    Stopped::Failed(_) => Phase::Failed,
                                    _ => Phase::Blocked,
                                };
                                show(
                                    &host,
                                    phase,
                                    why.message(&config, host.language()),
                                    String::new(),
                                );
                            }
                        },
                    }
                }
            },
        );
    }
    let staged = RefCell::new(None::<StagedUpdate>);
    let dismissed = Cell::new(false);
    Rc::new(move |action| {
        let _keep_alive = &timer;
        match action {
            Action::Check if !replaced.get() && !active.get() => {
                let update = backend.staged();
                let version = update.version.clone();
                *staged.borrow_mut() = Some(update);
                show(
                    &host,
                    Phase::Available,
                    config.format_status(&StatusState::Available(version.clone()), host.language()),
                    version,
                );
            }
            Action::Dismiss if active.get() => cancel.store(true, Ordering::SeqCst),
            Action::Dismiss => {
                dismissed.set(true);
                show(&host, Phase::Idle, String::new(), String::new());
            }
            Action::Refresh if replaced.get() && !dismissed.get() => {
                show(&host, Phase::RelaunchFailed, String::new(), String::new())
            }
            Action::Install if !replaced.get() => {
                let update = staged.borrow().clone().unwrap();
                active.set(true);
                cancel.store(false, Ordering::SeqCst);
                let (cancel, backend, tx) = (cancel.clone(), backend.clone(), tx.clone());
                let initiator = window.initiator();
                let lang = host.language();
                show(
                    &host,
                    Phase::Waiting,
                    Progress::Asking.message(&config, lang),
                    String::new(),
                );
                std::thread::spawn(move || {
                    let result = backend.install(&initiator, &update, lang, &cancel, &mut |step| {
                        let _ = tx.send(Event::Step(step));
                    });
                    let _ = tx.send(Event::Finished(Box::new(result)));
                });
            }
            _ => {}
        }
    })
}
