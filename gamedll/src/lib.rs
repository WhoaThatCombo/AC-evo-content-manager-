//! EVO keeps a list of the 696 graphics pipelines it needs and has the
//! driver make every one of them at each start: some 20 processor cores for
//! 15 seconds, as the driver's own cache answers in few of the starts. Here
//! the finished ones are kept (what ID3D12PipelineState::GetCachedBlob
//! gives) and handed over with the next request.
//!
//! Safe by itself: Direct3D takes such a blob only with exactly the request
//! it was made for, on the same card and driver. All else it refuses, and
//! then the pipeline is made the usual way. So a wrong key, a new driver or a
//! damaged file cost time, never a wrong picture.
//!
//! The game makes its pipelines at one place, found by the shape of its code
//! (hook.rs). Is it not there, or there twice, nothing is changed.
//!
//! And more of what stood in the way of a start, each for itself and only where
//! the game's code is as it is known here:
//!   - files that the game stands still for are asked for beforehand (ahead.rs)
//!     and go to the front of its loading queue (first.rs)
//!   - the same for the bytes of files that the main thread reads (reads.rs)
//!   - the threads that load do not fight for that queue (lock.rs, jobs.rs)
//!   - the listing of a package is sorted faster (sorts.rs)
//!   - the length of a racing line without 17 million calls of pow (power.rs)
//!   - no sleep of half a second before the first frame (hook.rs, FRAME)

pub mod ahead;
pub mod code;
pub mod first;
pub mod hook;
pub mod jobs;
pub mod lock;
pub mod power;
pub mod reads;
pub mod sorts;
pub mod store;
pub mod stream;
