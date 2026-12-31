//! Which of the signals usher catches were ignored when it started (`nohup`, a script's
//! background job). Catching one would undo that, so those are left alone.

use std::{
    fs, io,
    sync::{Arc, atomic::AtomicBool},
    thread,
};

use nix::sys::signal::{SigSet, Signal, raise};

const CAUGHT: [Signal; 3] = [Signal::SIGHUP, Signal::SIGINT, Signal::SIGTERM];

/// The numbers of the signals to catch: those of the three not ignored.
pub(crate) fn not_ignored() -> io::Result<Vec<i32>> {
    // Chosen when run, so that both ways compile everywhere. Where the file exists an
    // ignored signal that is blocked stays pending, and the probe would miss it.
    let ignored = match fs::read_to_string("/proc/self/status") {
        Ok(status) => parse_sig_ign(&status)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => probe()?,
        Err(err) => return Err(err),
    };
    Ok(CAUGHT
        .iter()
        .map(|&signal| signal as i32)
        .filter(|&number| ignored & bit(number) == 0)
        .collect())
}

fn bit(number: i32) -> u64 {
    1 << (number - 1)
}

/// The `SigIgn` mask of a `/proc/<pid>/status` text: hex, bit n-1 for signal n.
fn parse_sig_ign(status: &str) -> io::Result<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .ok_or_else(|| io::Error::other("no SigIgn mask in the process status"))
}

/// For macOS, which drops an ignored signal even while it is blocked: a thread of its own
/// blocks the signals, raises each at itself and reads what arrives. SIGWINCH is raised
/// too, as the mark that ends the read. It has a handler first, so it is never ignored,
/// and its default is to do nothing, so the handler takes nothing away. On a Linux with no
/// `/proc` an ignored signal stays pending, so this reads it as not ignored and it is
/// caught.
fn probe() -> io::Result<u64> {
    signal_hook::flag::register(Signal::SIGWINCH as i32, Arc::new(AtomicBool::new(false)))?;
    let read = thread::Builder::new().spawn(|| -> nix::Result<u64> {
        let mut set = SigSet::empty();
        for signal in CAUGHT.into_iter().chain([Signal::SIGWINCH]) {
            set.add(signal);
        }
        set.thread_block()?;
        for signal in CAUGHT.into_iter().chain([Signal::SIGWINCH]) {
            raise(signal)?;
        }
        let mut ignored = CAUGHT.iter().fold(0, |all, &s| all | bit(s as i32));
        loop {
            // The lowest number is read first, and SIGWINCH's is the highest of these.
            let arrived = set.wait()?;
            if arrived == Signal::SIGWINCH {
                return Ok(ignored);
            }
            ignored &= !bit(arrived as i32);
        }
    })?;
    read.join()
        .map_err(|_| io::Error::other("the signal probe stopped"))?
        .map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sig_ign_mask_is_read_as_hex_with_bit_n_minus_one_for_signal_n() {
        let status = "Name:\tusher\nSigBlk:\t0000000000000000\nSigIgn:\t0000000000001003\n";
        let ignored = parse_sig_ign(status).expect("a mask");
        assert_ne!(ignored & bit(1), 0);
        assert_ne!(ignored & bit(2), 0);
        assert_ne!(ignored & bit(13), 0);
        assert_eq!(ignored & bit(15), 0);
    }

    #[test]
    fn a_status_with_no_readable_mask_is_an_error() {
        assert!(parse_sig_ign("Name:\tusher\n").is_err());
        assert!(parse_sig_ign("SigIgn:\tnot hex\n").is_err());
    }
}
