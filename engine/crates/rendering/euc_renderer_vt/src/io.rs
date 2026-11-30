//! Streaming pages through the IO service.
//!
//! A cooked virtual texture is an asset (level 0 is the `MVTX` file). [`VtOpen`] reads its
//! header and then its index; [`IoPageSource`] reads each page as a byte range of the asset,
//! with the request's priority, a deadline in frames and the texture stream category, and polls
//! the handles once a frame. Nothing here waits.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use euc_asset_db::AssetId;
use euc_io::{
    Deadline, Io, IoPriority, IoRequest, IoSource, RequestHandle, RequestStatus, StreamCategory,
};
use web_time::Instant;

use crate::format::VtIndex;
use crate::layout::{PageKey, VirtualTextureId};
use crate::system::{PageArrival, PageSource};
use crate::VtError;

/// Tag on every page read, for the IO trace.
pub const VT_IO_TAG: &str = "vt.page";

fn range_request(asset: AssetId, offset: u64, len: u64, priority: IoPriority) -> IoRequest {
    IoRequest {
        source: IoSource::AssetRange {
            id: asset,
            offset,
            len,
        },
        priority,
        deadline: Deadline::Asap,
        category: StreamCategory::Textures,
        tag: VT_IO_TAG.to_string(),
    }
}

/// The reads that open a cooked virtual texture: its header, then its index.
pub struct VtOpen {
    asset: AssetId,
    header: Option<RequestHandle>,
    index: Option<RequestHandle>,
}

impl VtOpen {
    /// Starts reading the header.
    pub fn start(io: &Io, asset: AssetId) -> Self {
        let header = io.request(range_request(
            asset,
            0,
            VtIndex::HEADER_BYTES as u64,
            IoPriority::Critical,
        ));
        Self {
            asset,
            header: Some(header),
            index: None,
        }
    }

    pub fn asset(&self) -> AssetId {
        self.asset
    }

    /// The index once it has been read; `None` while reads are in flight.
    pub fn poll(&mut self, io: &Io) -> Option<Result<VtIndex, VtError>> {
        if let Some(header) = &self.header {
            let bytes = finished(header)?;
            self.header = None;
            let len = match bytes.and_then(|b| Ok(VtIndex::prefix_len(&b)?)) {
                Ok(len) => len,
                Err(e) => return Some(Err(e)),
            };
            self.index = Some(io.request(range_request(self.asset, 0, len, IoPriority::Critical)));
        }
        let index = self.index.as_ref()?;
        let bytes = finished(index)?;
        self.index = None;
        Some(bytes.and_then(|b| Ok(VtIndex::decode(&b)?)))
    }
}

/// The bytes of a finished read; `None` while it is queued or in flight.
fn finished(handle: &RequestHandle) -> Option<Result<Vec<u8>, VtError>> {
    match handle.status() {
        RequestStatus::Queued | RequestStatus::InFlight => None,
        RequestStatus::Done => Some(
            handle
                .take_bytes()
                .ok_or_else(|| VtError::Io("the read's bytes were taken".into())),
        ),
        RequestStatus::Failed(e) => Some(Err(VtError::Io(e.to_string()))),
        RequestStatus::Cancelled => Some(Err(VtError::Io("cancelled".into()))),
    }
}

/// A [`PageSource`] over the IO service.
pub struct IoPageSource {
    io: Arc<Io>,
    textures: BTreeMap<VirtualTextureId, (AssetId, VtIndex)>,
    in_flight: BTreeMap<PageKey, RequestHandle>,
    frame_period: Duration,
}

impl IoPageSource {
    /// Deadlines count frames of 1/60 s until [`IoPageSource::with_frame_period`] says otherwise.
    pub fn new(io: Arc<Io>) -> Self {
        Self {
            io,
            textures: BTreeMap::new(),
            in_flight: BTreeMap::new(),
            frame_period: Duration::from_micros(16_667),
        }
    }

    pub fn with_frame_period(mut self, period: Duration) -> Self {
        self.frame_period = period;
        self
    }

    /// Where a texture's pages are: its asset and the index [`VtOpen`] read.
    pub fn insert(&mut self, id: VirtualTextureId, asset: AssetId, index: VtIndex) {
        self.textures.insert(id, (asset, index));
    }

    /// Forgets a texture and cancels its reads.
    pub fn remove(&mut self, id: VirtualTextureId) {
        self.textures.remove(&id);
        let keys: Vec<PageKey> = self
            .in_flight
            .keys()
            .filter(|k| k.vt == id)
            .copied()
            .collect();
        for key in keys {
            self.cancel(key);
        }
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }
}

impl PageSource for IoPageSource {
    fn request(&mut self, key: PageKey, priority: IoPriority, deadline_frames: u32) {
        let Some((asset, index)) = self.textures.get(&key.vt) else {
            return;
        };
        let Some((offset, len)) = index.page_range(key.mip, key.x.into(), key.y.into()) else {
            return;
        };
        let mut request = range_request(*asset, offset, u64::from(len), priority);
        request.deadline = Deadline::By(Instant::now() + self.frame_period * deadline_frames);
        let handle = self.io.request(request);
        self.in_flight.insert(key, handle);
    }

    fn cancel(&mut self, key: PageKey) {
        if let Some(handle) = self.in_flight.remove(&key) {
            handle.cancel();
        }
    }

    fn poll(&mut self, out: &mut Vec<PageArrival>) {
        let mut done = Vec::new();
        for (key, handle) in &self.in_flight {
            if let Some(bytes) = finished(handle) {
                done.push(*key);
                out.push(PageArrival { key: *key, bytes });
            }
        }
        for key in done {
            self.in_flight.remove(&key);
        }
    }
}
