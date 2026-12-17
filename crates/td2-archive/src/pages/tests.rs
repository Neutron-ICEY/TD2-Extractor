use super::{Chunk, PAGE};

fn marked(pages: Vec<u16>) -> Chunk {
    Chunk {
        package_id: 0,
        offset: 8,
        stored_size: 2,
        decoded_size: PAGE,
        compressed: true,
        encrypted: true,
        pages,
    }
}

#[test]
fn raw_pages_do_not_count_as_blocked_even_with_the_marker() {
    let mut c = marked(vec![0, 6, 4]);
    c.decoded_size = 2 * PAGE + 4;
    c.stored_size = PAGE + 6 + 4;
    assert_eq!(c.page_count(), 3);
    assert_eq!(c.unsupported_page_indices().collect::<Vec<_>>(), [1]);
    c.encrypted = false;
    assert_eq!(c.unsupported_page_indices().next(), None);
}

#[test]
fn implicit_pages_and_raw_chunks_need_no_table() {
    let mut c = marked(Vec::new());
    assert_eq!(c.page_count(), 1);
    assert_eq!(c.unsupported_page_indices().collect::<Vec<_>>(), [0]);
    c.compressed = false;
    c.stored_size = c.decoded_size;
    assert_eq!(c.unsupported_page_indices().next(), None);
    c.stored_size = 0;
    c.decoded_size = 0;
    assert_eq!(c.page_count(), 0);
    assert_eq!(c.unsupported_page_indices().next(), None);
}

#[cfg(panic = "unwind")]
#[test]
fn decoder_panic_becomes_corrupt_without_forwarding_the_payload() {
    let mut scratch = [0u8; 4];
    let result: super::Result<usize> = super::guard_page_decode(|| {
        scratch[0] = 1;
        panic!("synthetic decoder failure");
    });
    assert_eq!(scratch[0], 1);
    assert!(matches!(result, Err(crate::Error::Corrupt(message))
        if !message.contains("synthetic decoder failure")));
}

#[test]
fn unsupported_codec_is_a_read_time_failure_with_page_context() {
    use crate::{Archive, Error, synthesis};
    let dir = tempfile::tempdir().unwrap();
    // An ordinary, unmarked page with a checksummed block header.
    let package = b"BERG\x25\0\0\0\x8c\x86";
    let mut trie = b"\x01xB\0\0\0\0".to_vec();
    trie.extend_from_slice(&[0x20, 32, 2, 0, 0, 0, 0, 0, 0, 0]);
    let toc = dir.path().join("sdf.sdftoc");
    std::fs::write(
        &toc,
        synthesis::wrap(&trie, package.len() as u32, &[]).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.path().join("sdf-A-0000.sdfdata"), package).unwrap();
    let archive = Archive::open(&toc).unwrap();
    let scan = archive
        .scan(|entry| {
            assert!(!entry.unsupported());
            assert_eq!(entry.unsupported_page_count(), 0);
            let error = archive
                .write_to(&entry, &mut std::io::sink(), &|| false)
                .unwrap_err();
            assert!(matches!(error, Error::UnsupportedEncoding(ref message)
            if message.contains("unsupported codec in package 0, chunk 0, page 0")));
            true
        })
        .unwrap();
    assert_eq!(scan.entries, 1);
}
