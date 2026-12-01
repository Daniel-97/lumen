//! Bounded subprocess output and wall-clock deadlines.
use std::io::{self, Read};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Run a command without allowing a stalled process or its output to grow forever.
pub fn output(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<Output> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let result = (|| {
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing stdout"))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("missing stderr"))?;
        rustix::fs::fcntl_setfl(&stdout, rustix::fs::OFlags::NONBLOCK)?;
        rustix::fs::fcntl_setfl(&stderr, rustix::fs::OFlags::NONBLOCK)?;
        let mut out = Vec::new();
        let mut err = Vec::new();
        let started = Instant::now();
        loop {
            drain(&mut stdout, &mut out, limit)?;
            drain(&mut stderr, &mut err, limit)?;
            if let Some(status) = child.try_wait()? {
                drain(&mut stdout, &mut out, limit)?;
                drain(&mut stderr, &mut err, limit)?;
                return Ok(Output {
                    status,
                    stdout: out,
                    stderr: err,
                });
            }
            if started.elapsed() >= timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "subprocess deadline exceeded",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn drain(reader: &mut impl Read, bytes: &mut Vec<u8>, limit: usize) -> io::Result<()> {
    let mut buffer = [0; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                if bytes.len().saturating_add(count) > limit {
                    return Err(io::Error::other("subprocess output limit exceeded"));
                }
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subprocesses_have_output_limits_and_deadlines() {
        let result = output(
            Command::new("sh").args(["-c", "printf hello"]),
            Duration::from_secs(1),
            32,
        );
        assert_eq!(result.map(|out| out.stdout).ok(), Some(b"hello".to_vec()));
        assert!(
            output(
                Command::new("sh").args(["-c", "printf hello"]),
                Duration::from_secs(1),
                2
            )
            .is_err()
        );
        let started = Instant::now();
        assert!(
            output(
                Command::new("sleep").arg("5"),
                Duration::from_millis(30),
                32
            )
            .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
