use std::ops::Range;

use crate::{
    Rdp,
    rdp::{Batch, Effects},
    rdram::{Rdram, Runs},
    replay::{BATCH_RECORD, FIELD_RECORD, put_runs, put_u32, put_words},
};

#[derive(Debug, Default)]
pub(crate) struct Stream {
    packet: u64,
    uploads: Runs,
    writes: Vec<Range<usize>>,
    bytes: Vec<u8>,
}

impl Stream {
    pub(crate) fn packet(&self) -> u64 {
        self.packet + 1
    }

    pub(crate) fn command(&mut self, rdram: &mut Rdram, rdp: &mut Rdp, effects: &Effects) {
        let busy = rdp.pending();
        let packet = self.packet() + u64::from(busy);
        let mut runs = Vec::new();
        for range in effects.ranges() {
            rdram.sync(&range, packet, &mut runs);
        }
        if !runs.is_empty() {
            if busy {
                self.close(&rdp.take_batch());
            }
            self.uploads.extend(runs);
        }
        for range in effects.writes.iter().flatten() {
            self.write(range.clone());
        }
    }

    pub(crate) fn end_field(
        &mut self,
        rdram: &mut Rdram,
        rdp: &mut Rdp,
        scan: Option<(Range<usize>, [u32; 9])>,
    ) {
        self.close(&rdp.take_batch());
        let (range, words) = scan.unwrap_or((0..0, [0; 9]));
        rdram.sync(&range, self.packet(), &mut self.uploads);
        self.close(&Batch::default());
        self.field(words);
    }

    pub(crate) fn write(&mut self, range: Range<usize>) {
        let mut merged = range;
        self.writes.retain(|other| {
            let apart = other.end < merged.start || merged.end < other.start;
            if !apart {
                merged = merged.start.min(other.start)..merged.end.max(other.end);
            }
            apart
        });
        self.writes.push(merged);
    }

    pub(crate) fn close(&mut self, batch: &Batch) {
        if batch.is_empty() && self.uploads.is_empty() {
            return;
        }
        self.packet += 1;
        let encoded = batch.encode();
        put_u32(&mut self.bytes, BATCH_RECORD);
        put_runs(&mut self.bytes, &std::mem::take(&mut self.uploads));
        for words in [
            &encoded.states,
            &encoded.draws,
            &encoded.passes,
            &encoded.loads,
            &encoded.segments,
            &encoded.bins,
        ] {
            put_words(&mut self.bytes, words);
        }
        let writes: Vec<u32> = std::mem::take(&mut self.writes)
            .into_iter()
            .flat_map(|range| [range.start as u32, range.end as u32])
            .collect();
        put_words(&mut self.bytes, &writes);
    }

    fn field(&mut self, scan: [u32; 9]) {
        put_u32(&mut self.bytes, FIELD_RECORD);
        scan.iter().for_each(|word| put_u32(&mut self.bytes, *word));
    }

    pub(crate) fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

#[cfg(test)]
pub(crate) mod tests;
