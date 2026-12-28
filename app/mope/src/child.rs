//! Shared bounded JSON-lines process transport. Child stderr is always discarded.
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Running {
    stdin: Option<ChildStdin>,
    child: Arc<Mutex<Child>>,
}

#[derive(Default)]
pub struct Runner {
    running: Arc<Mutex<Option<Running>>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Runner {
    pub fn start(
        &mut self,
        program: &Path,
        args: &[String],
        limit: usize,
        started: impl FnOnce(),
        mut line: impl FnMut(&str) + Send + 'static,
        finished: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        self.stop();
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "child could not start".to_string())?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stdin = child.stdin.take();
        let child = Arc::new(Mutex::new(child));
        *lock(&self.running) = Some(Running {
            stdin,
            child: child.clone(),
        });
        started();
        let running = self.running.clone();
        self.reader = Some(thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut bytes = Vec::new();
            let mut oversized = false;
            loop {
                let available = match reader.fill_buf() {
                    Ok(b) if !b.is_empty() => b,
                    _ => break,
                };
                let end = available.iter().position(|b| *b == b'\n');
                let n = end.map_or(available.len(), |i| i + 1);
                if bytes.len() + n > limit + 2 {
                    oversized = true;
                }
                if !oversized {
                    bytes.extend_from_slice(&available[..n]);
                }
                reader.consume(n);
                if end.is_some() {
                    if !oversized {
                        if bytes.last() == Some(&b'\n') {
                            bytes.pop();
                        }
                        if bytes.last() == Some(&b'\r') {
                            bytes.pop();
                        }
                        if bytes.len() <= limit
                            && let Ok(text) = std::str::from_utf8(&bytes)
                        {
                            line(text);
                        }
                    }
                    bytes.clear();
                    oversized = false;
                }
            }
            while let Ok(None) = { lock(&child).try_wait() } {
                thread::sleep(Duration::from_millis(10));
            }
            *lock(&running) = None;
            finished();
        }));
        Ok(())
    }

    pub fn send(&self, text: &str) -> Result<(), String> {
        let mut running = lock(&self.running);
        let Some(stdin) = running.as_mut().and_then(|r| r.stdin.as_mut()) else {
            return Err("voice is off".into());
        };
        writeln!(stdin, "{text}")
            .and_then(|_| stdin.flush())
            .map_err(|_| "child stdin closed".into())
    }

    pub fn stop(&mut self) {
        {
            let mut running = lock(&self.running);
            if let Some(r) = running.as_mut() {
                r.stdin.take();
            }
        }
        self.wait(Duration::from_millis(500));
    }

    /// Wait for natural completion without closing stdin; kill and reap on timeout.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        let Some(reader) = self.reader.take() else {
            return true;
        };
        let deadline = Instant::now() + timeout;
        while !reader.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let finished = reader.is_finished();
        if !finished && let Some(r) = lock(&self.running).as_ref() {
            let _ = lock(&r.child).kill();
        }
        let _ = reader.join();
        finished
    }
}
