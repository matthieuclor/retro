use std::{
    cell::{Cell, RefCell, UnsafeCell},
    collections::VecDeque,
    hint,
    ops::Range,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle, Thread},
};

use crate::rdp::{Effects, Rdp};

enum Message {
    Words(Vec<u64>),
    Capture(Range<usize>),
}

pub(crate) const PAGE_SHIFT: u32 = 10;
const SETTLED: usize = 0;
const WRITTEN: usize = 1;
const SPINS: u32 = 64;
const CLEAN: u64 = u64::MAX;
pub(crate) const BLOCK: usize = 64;

pub(crate) type Runs = Vec<(u32, Vec<u8>)>;

pub(crate) struct Cells(Box<[UnsafeCell<u8>]>);

unsafe impl Sync for Cells {}

impl Cells {
    pub(crate) fn new(length: usize) -> Self {
        let bytes = Box::into_raw(vec![0u8; length].into_boxed_slice());
        Self(unsafe { Box::from_raw(bytes as *mut [UnsafeCell<u8>]) })
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) unsafe fn bytes(&self, range: Range<usize>) -> Option<&[u8]> {
        let cells = self.0.get(range)?;
        Some(unsafe {
            std::slice::from_raw_parts(UnsafeCell::raw_get(cells.as_ptr()), cells.len())
        })
    }

    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn bytes_mut(&self, range: Range<usize>) -> Option<&mut [u8]> {
        let cells = self.0.get(range)?;
        Some(unsafe {
            std::slice::from_raw_parts_mut(UnsafeCell::raw_get(cells.as_ptr()), cells.len())
        })
    }
}

#[cfg(test)]
impl From<&[u8]> for Cells {
    fn from(bytes: &[u8]) -> Self {
        let cells = Self::new(bytes.len());
        unsafe { cells.bytes_mut(0..bytes.len()) }
            .unwrap_or_default()
            .copy_from_slice(bytes);
        cells
    }
}

#[cfg(test)]
impl Cells {
    pub(crate) fn to_vec(&self) -> Vec<u8> {
        unsafe { self.bytes(0..self.len()) }
            .unwrap_or_default()
            .to_vec()
    }
}

#[cfg(test)]
impl From<&[u8]> for Rdram {
    fn from(bytes: &[u8]) -> Self {
        let mut rdram = Self::new(bytes.len());
        rdram.whole_mut().copy_from_slice(bytes);
        rdram
    }
}

struct Shared {
    cells: Cells,
    done: AtomicU64,
    waiting: AtomicU64,
    waiter: Mutex<Option<Thread>>,
    captured: Mutex<VecDeque<Vec<u8>>>,
}

impl Shared {
    fn finish(&self, done: u64) {
        self.done.store(done, Ordering::SeqCst);
        let waiting = self.waiting.load(Ordering::SeqCst);
        if waiting != 0 && done >= waiting {
            self.waiter
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .for_each(Thread::unpark);
        }
    }
}

struct Worker {
    sender: Sender<Message>,
    batch: RefCell<Vec<u64>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn(mut rdp: Box<Rdp>, shared: Arc<Shared>) -> Self {
        let (sender, receiver) = mpsc::channel::<Message>();
        let thread = thread::spawn(move || {
            let mut done = shared.done.load(Ordering::Relaxed);
            for message in receiver {
                match message {
                    Message::Words(batch) => {
                        for word in batch {
                            if rdp.push(word, &shared.cells) {
                                done += 1;
                                shared.finish(done);
                            }
                        }
                    }
                    Message::Capture(range) => {
                        let bytes = unsafe { shared.cells.bytes(range) }.unwrap_or_default();
                        shared
                            .captured
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push_back(bytes.to_vec());
                        done += 1;
                        shared.finish(done);
                    }
                }
            }
        });
        Self {
            sender,
            batch: RefCell::new(Vec::new()),
            thread: Some(thread),
        }
    }

    fn flush(&self) {
        let batch = std::mem::take(&mut *self.batch.borrow_mut());
        if !batch.is_empty() {
            self.send(Message::Words(batch));
        }
    }

    fn send(&self, message: Message) {
        self.sender.send(message).expect("the RDP thread stopped");
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(std::mem::replace(&mut self.sender, mpsc::channel().0));
        self.thread
            .take()
            .into_iter()
            .for_each(|thread| thread.join().expect("the RDP thread panicked"));
    }
}

pub(crate) struct Rdram {
    shared: Arc<Shared>,
    fences: Box<[Cell<u64>]>,
    touched: usize,
    issued: u64,
    worker: Option<Worker>,
    tracker: Option<Box<Tracker>>,
}

struct Tracker {
    shadow: Vec<u8>,
    uploaded: Vec<u64>,
}

impl Rdram {
    pub(crate) fn new(length: usize) -> Self {
        let pages = length.div_ceil(1 << PAGE_SHIFT);
        Self {
            shared: Arc::new(Shared {
                cells: Cells::new(length),
                done: AtomicU64::new(0),
                waiting: AtomicU64::new(0),
                waiter: Mutex::new(None),
                captured: Mutex::new(VecDeque::new()),
            }),
            fences: (0..WRITTEN + 2 * pages).map(|_| Cell::new(0)).collect(),
            touched: WRITTEN + pages,
            issued: 0,
            worker: None,
            tracker: None,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.shared.cells.len()
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.shared.cells
    }

    pub(crate) fn pointer(&self) -> *mut u8 {
        UnsafeCell::raw_get(self.shared.cells.0.as_ptr())
    }

    pub(crate) fn fences(&self) -> &[Cell<u64>] {
        &self.fences
    }

    #[inline(always)]
    pub(crate) fn load<const N: usize>(&self, offset: usize) -> Option<[u8; N]> {
        let end = offset.checked_add(N).filter(|&end| end <= self.len())?;
        self.settle_pair(WRITTEN, offset, end);
        let bytes = unsafe { self.shared.cells.bytes(offset..end) }?;
        Some(bytes.try_into().unwrap_or([0; N]))
    }

    #[inline(always)]
    pub(crate) fn store<const N: usize>(&mut self, offset: usize, bytes: [u8; N]) -> bool {
        let Some(end) = offset.checked_add(N).filter(|&end| end <= self.len()) else {
            return false;
        };
        self.settle_pair(self.touched, offset, end);
        unsafe { self.shared.cells.bytes_mut(offset..end) }
            .map(|target| target.copy_from_slice(&bytes))
            .is_some()
    }

    pub(crate) fn view(&self, range: Range<usize>) -> Option<&[u8]> {
        self.settle_range(WRITTEN, &range);
        unsafe { self.shared.cells.bytes(range) }
    }

    pub(crate) fn view_mut(&mut self, range: Range<usize>) -> Option<&mut [u8]> {
        self.settle_range(self.touched, &range);
        unsafe { self.shared.cells.bytes_mut(range) }
    }

    pub(crate) fn whole_mut(&mut self) -> &mut [u8] {
        self.wait(self.issued);
        if self.tracker.is_some() {
            self.fences[self.touched..]
                .iter()
                .for_each(|fence| fence.set(0));
        }
        unsafe { self.shared.cells.bytes_mut(0..self.len()) }.unwrap_or_default()
    }

    pub(crate) fn whole(&self) -> &[u8] {
        self.wait(self.issued);
        unsafe { self.shared.cells.bytes(0..self.len()) }.unwrap_or_default()
    }

    pub(crate) fn issue(&mut self, effects: &Effects) {
        if self.tracker.is_some() {
            return;
        }
        self.issued += 1;
        let issued = self.issued;
        if let Some(range) = &effects.reads {
            self.mark(range, false, issued);
        }
        for range in effects.writes.iter().flatten() {
            self.mark(range, true, issued);
        }
    }

    pub(crate) fn complete(&self) {
        let done = &self.shared.done;
        done.store(done.load(Ordering::Relaxed) + 1, Ordering::Release);
    }

    pub(crate) fn queue(&self, word: u64) {
        if let Some(worker) = &self.worker {
            worker.batch.borrow_mut().push(word);
        }
    }

    pub(crate) fn flush(&self) {
        if let Some(worker) = &self.worker {
            worker.flush();
        }
    }

    pub(crate) fn capture(&mut self, range: Range<usize>) -> Option<u64> {
        if range.end > self.len() || self.worker.is_none() {
            return None;
        }
        self.issue(&Effects {
            reads: Some(range.clone()),
            writes: [None, None],
            sync: false,
            clocks: 0,
        });
        let worker = self.worker.as_ref()?;
        worker.flush();
        worker.send(Message::Capture(range));
        Some(self.issued)
    }

    pub(crate) fn ready(&self, ticket: u64) -> bool {
        ticket <= self.fences[SETTLED].get() || self.reached(ticket)
    }

    pub(crate) fn captured(&self, ticket: u64) -> Vec<u8> {
        self.wait(ticket);
        self.shared
            .captured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or_default()
    }

    pub(crate) fn spawn(&mut self, rdp: Box<Rdp>) {
        self.worker = Some(Worker::spawn(rdp, Arc::clone(&self.shared)));
    }

    pub(crate) fn track(&mut self) -> bool {
        if self.worker.is_some() {
            return false;
        }
        let pages = self.fences.len() - self.touched;
        self.tracker.get_or_insert_with(|| {
            Box::new(Tracker {
                shadow: vec![0; pages << PAGE_SHIFT],
                uploaded: vec![0; pages],
            })
        });
        self.fences[self.touched..]
            .iter()
            .for_each(|fence| fence.set(0));
        true
    }

    pub(crate) fn sync(&mut self, range: &Range<usize>, packet: u64, runs: &mut Runs) {
        let end = range.end.min(self.len());
        let Some(tracker) = self.tracker.as_deref_mut().filter(|_| range.start < end) else {
            return;
        };
        let bytes =
            unsafe { self.shared.cells.bytes(0..self.shared.cells.len()) }.unwrap_or_default();
        for page in range.start >> PAGE_SHIFT..=(end - 1) >> PAGE_SHIFT {
            let fence = &self.fences[self.touched + page];
            if fence.get() == CLEAN {
                continue;
            }
            fence.set(CLEAN);
            tracker.uploaded[page] = packet;
            let first = page << PAGE_SHIFT;
            let last = (first + (1 << PAGE_SHIFT)).min(bytes.len());
            for offset in (first..last).step_by(BLOCK) {
                let block = offset..(offset + BLOCK).min(last);
                if bytes[block.clone()] == tracker.shadow[block.clone()] {
                    continue;
                }
                tracker.shadow[block.clone()].copy_from_slice(&bytes[block.clone()]);
                match runs.last_mut() {
                    Some((start, data)) if *start as usize + data.len() == offset => {
                        data.extend_from_slice(&bytes[block]);
                    }
                    _ => runs.push((offset as u32, bytes[block].to_vec())),
                }
            }
        }
    }

    pub(crate) fn write_back(&mut self, executed: u64, start: usize, data: &[u8]) {
        let end = start.saturating_add(data.len()).min(self.len());
        let Some(tracker) = self.tracker.as_deref_mut() else {
            return;
        };
        let cells = unsafe { self.shared.cells.bytes_mut(start.min(end)..end) }.unwrap_or_default();
        let shadow = &mut tracker.shadow[start.min(end)..end];
        for (index, ((cell, kept), &value)) in cells.iter_mut().zip(shadow).zip(data).enumerate() {
            if tracker.uploaded[(start + index) >> PAGE_SHIFT] > executed {
                continue;
            }
            if *cell == *kept {
                *cell = value;
            }
            *kept = value;
        }
    }

    fn mark(&mut self, range: &Range<usize>, write: bool, issued: u64) {
        let end = range.end.min(self.len());
        if range.start >= end {
            return;
        }
        let (first, last) = (range.start >> PAGE_SHIFT, (end - 1) >> PAGE_SHIFT);
        let tables = [WRITTEN, self.touched];
        for &table in &tables[usize::from(!write)..] {
            for fence in &self.fences[table + first..=table + last] {
                fence.set(issued);
            }
        }
    }

    #[inline(always)]
    fn settle_pair(&self, table: usize, start: usize, end: usize) {
        let fence = |offset: usize| self.fences[table + (offset >> PAGE_SHIFT)].get();
        let fence = fence(start).max(fence(end - 1));
        if fence > self.fences[SETTLED].get() {
            self.settle(table, start..end, fence);
        }
    }

    fn settle_range(&self, table: usize, range: &Range<usize>) {
        if range.start >= range.end || range.end > self.len() {
            return;
        }
        let pages = table + (range.start >> PAGE_SHIFT)..=table + ((range.end - 1) >> PAGE_SHIFT);
        let fence = self.fences[pages].iter().map(Cell::get).max().unwrap_or(0);
        if fence > self.fences[SETTLED].get() {
            self.settle(table, range.clone(), fence);
        }
    }

    #[cold]
    fn settle(&self, table: usize, range: Range<usize>, fence: u64) {
        if self.tracker.is_none() {
            return self.wait(fence);
        }
        let pages = table + (range.start >> PAGE_SHIFT)..=table + ((range.end - 1) >> PAGE_SHIFT);
        self.fences[pages].iter().for_each(|fence| fence.set(0));
    }

    #[cold]
    fn wait(&self, fence: u64) {
        self.flush();
        for _ in 0..SPINS {
            if self.reached(fence) {
                return;
            }
            hint::spin_loop();
        }
        *self
            .shared
            .waiter
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(thread::current());
        self.shared.waiting.store(fence, Ordering::SeqCst);
        while !self.reached(fence) {
            thread::park();
        }
        self.shared.waiting.store(0, Ordering::SeqCst);
    }

    fn reached(&self, fence: u64) -> bool {
        let done = self.shared.done.load(Ordering::SeqCst);
        if done >= fence {
            self.fences[SETTLED].set(done);
        }
        done >= fence
    }
}

#[cfg(test)]
mod tests;
