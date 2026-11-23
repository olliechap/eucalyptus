//! MCP-31: a resource on disk is read a page at a time. A counting allocator watches the
//! largest allocation made while pages of a 64 MiB resource are read: no read may allocate more
//! than about one page, which a read of the whole file would.

use euc_agent_surface::resources::Resources;
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[test]
fn a_large_resource_is_read_one_page_at_a_time() {
    let dir = std::env::temp_dir().join(format!("euc-resource-pages-{}", std::process::id()));
    let store = Resources::on_disk(dir.clone(), 128 << 20).unwrap();
    let size = 64usize << 20;
    let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    let info = store
        .put("capture", "big", "application/octet-stream", &bytes)
        .unwrap();
    drop(bytes);
    const PAGE: usize = 16 << 10;
    let mut offset = 0u64;
    let mut pages = 0;
    GLOBAL.reset_largest();
    while offset < size as u64 && pages < 64 {
        let (page, total) = store.read_range(&info.uri, offset, PAGE).unwrap();
        assert_eq!(total, size as u64);
        assert_eq!(page.len(), PAGE);
        assert_eq!(page[0], (offset % 251) as u8);
        // Pages spread over the file, so a whole-file read anywhere would show.
        offset += (size / 64) as u64;
        pages += 1;
    }
    let largest = GLOBAL.largest_allocation();
    assert!(
        largest <= 2 * PAGE as u64,
        "a read allocated {largest} bytes"
    );
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
}
