use crate::error::Result;
use crate::TraceData;
use ratatui::crossterm::event::{
    self, Event as CrosstermEvent, KeyEvent, KeyEventKind, MouseEvent, Sequence,
};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::thread;
use std::time::{Duration, Instant};

/// Terminal events.
#[derive(Debug)]
pub enum Event {
    /// Terminal tick.
    Tick,
    /// Key press.
    Key(KeyEvent),
    /// Mouse click/scroll.
    Mouse(MouseEvent),
    /// Terminal resize.
    Resize(u16, u16),
    /// A message from the terminal, which can be for OSC 508.
    Sequence(Sequence),
    /// Result of `strings` call.
    FileStrings(Result<Vec<(String, u64)>>),
    /// Trace system calls.
    Trace,
    /// Results of tracer.
    TraceResult(Result<TraceData>),
    /// Restart TUI with a new path.
    Restart(Option<PathBuf>),
}

/// Terminal event handler.
#[allow(dead_code)]
#[derive(Debug)]
pub struct EventHandler {
    /// Event sender channel.
    pub sender: mpsc::Sender<Event>,
    /// Event receiver channel.
    receiver: mpsc::Receiver<Event>,
    /// Event handler thread.
    handler: thread::JoinHandle<()>,
    /// Is the key input disabled?
    pub key_input_disabled: Arc<AtomicBool>,
    /// Is it listening for events?
    running: Arc<AtomicBool>,
    /// Is it waiting for terminal events, or reading one?
    reading: Arc<AtomicBool>,
}

impl EventHandler {
    /// Constructs a new instance of [`EventHandler`].
    pub fn new(tick_rate: u64) -> Self {
        let tick_rate = Duration::from_millis(tick_rate);
        let (sender, receiver) = mpsc::channel();
        let key_input_disabled = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let reading = Arc::new(AtomicBool::new(false));
        let handler = {
            let sender = sender.clone();
            let key_input_disabled = key_input_disabled.clone();
            let running = running.clone();
            let reading = reading.clone();
            thread::spawn(move || {
                let mut last_tick = Instant::now();
                while running.load(Ordering::SeqCst) {
                    let timeout = tick_rate
                        .checked_sub(last_tick.elapsed())
                        .unwrap_or(tick_rate);
                    // Set before looking at the flags, so that wait_until_quiet can't miss it.
                    reading.store(true, Ordering::SeqCst);
                    if key_input_disabled.load(Ordering::SeqCst) || !running.load(Ordering::SeqCst)
                    {
                        reading.store(false, Ordering::SeqCst);
                        thread::sleep(timeout);
                        continue;
                    } else if event::poll(timeout).expect("no events available") {
                        match event::read().expect("unable to read event") {
                            CrosstermEvent::Key(e) if e.kind == KeyEventKind::Press => {
                                sender.send(Event::Key(e))
                            }
                            CrosstermEvent::Key(_) => Ok(()),
                            CrosstermEvent::Mouse(e) => sender.send(Event::Mouse(e)),
                            CrosstermEvent::Resize(w, h) => sender.send(Event::Resize(w, h)),
                            CrosstermEvent::Sequence(s) => sender.send(Event::Sequence(s)),
                            _ => Ok(()),
                        }
                        .expect("failed to send terminal event")
                    }
                    reading.store(false, Ordering::SeqCst);

                    if last_tick.elapsed() >= tick_rate {
                        sender.send(Event::Tick).expect("failed to send tick event");
                        last_tick = Instant::now();
                    }
                }
            })
        };
        Self {
            sender,
            receiver,
            handler,
            key_input_disabled,
            running,
            reading,
        }
    }

    /// Receive the next event from the handler thread.
    ///
    /// This function will always block the current thread if
    /// there is no data available and it's possible for more data to be sent.
    pub fn next(&self) -> Result<Event> {
        Ok(self.receiver.recv()?)
    }

    /// Stops the event listener.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Waits until the handler is done with the terminal, after it has been stopped or paused.
    pub fn wait_until_quiet(&self) {
        while self.reading.load(Ordering::SeqCst) && !self.handler.is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
    }
}
