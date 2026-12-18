//! A wait can return any result, including cancellation or an error. Task
//! loops verify safety, not progress of a socket, timer, or channel.
use core::future::Future;
use vstd::prelude::*;

verus! {

/// The adapter invokes a monomorphized async operation. The result is
/// intentionally unconstrained: the caller must handle every outcome.
pub trait Io<Input, Output> {
    type Pending: Future<Output = Output> + Send;

    fn start(&self, input: Input) -> Self::Pending;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop { Input, Output, Invalid, Failed }

/// A read transfers ownership of its reusable vector back to the task.
pub struct Read<B> {
    pub buffers: Vec<B>,
    pub filled: usize,
}

pub open spec fn invalid<B>(r: Read<B>) -> bool {
    r.filled == 0 || r.filled > r.buffers.len() || r.filled > super::device::BATCH_SIZE
}

impl<B> Read<B> {
    #[inline]
    pub fn valid(&self) -> (ok: bool)
        ensures ok == !invalid(*self),
    {
        self.filled > 0 && self.filled <= self.buffers.len() && self.filled <= super::device::BATCH_SIZE
    }
}

/// Platform-independent part of TUN error classification. `gone` denotes
/// BrokenPipe, NotConnected or UnexpectedEof from std::io.
pub enum Platform { Linux, Bsd, Windows, Other }

pub fn fatal(platform: Platform, gone: bool, code: Option<i32>) -> (stop: bool)
    ensures stop == (gone || match platform {
        Platform::Linux => code == Some(9) || code == Some(19) || code == Some(77),
        Platform::Bsd => code == Some(6) || code == Some(9) || code == Some(19),
        Platform::Windows => code == Some(6) || code == Some(31) || code == Some(1167),
        Platform::Other => false,
    }),
{
    gone || match platform {
        Platform::Linux => matches!(code, Some(9 | 19 | 77)),
        Platform::Bsd => matches!(code, Some(6 | 9 | 19)),
        Platform::Windows => matches!(code, Some(6 | 31 | 1167)),
        Platform::Other => false,
    }
}

/// One demand wakeup per two seconds, except for initial and parked peers.
#[inline]
pub fn wake(unparked: bool, now: u64, last: u64) -> (yes: bool)
    ensures yes == (unparked || last == 0 || now >= last + 2000),
{
    unparked || last == 0 || now.saturating_sub(last) >= 2_000
}

#[inline]
pub fn refresh_clock(now: u64, last: u64) -> (yes: bool)
    ensures yes == (now >= last + 1000),
{
    now.saturating_sub(last) >= 1000
}

#[inline]
pub fn new_error_count(errors: u32) -> (n: u32)
    ensures n == if errors < u32::MAX { errors + 1 } else { errors as int }, (n > 16) == (errors >= 16),
{
    errors.saturating_add(1)
}

} // verus!
