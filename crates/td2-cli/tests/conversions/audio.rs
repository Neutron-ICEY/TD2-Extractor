//! RIFF PCM, an unknown tag and a bank without embedded media.
use super::{bytes, fixture, fs};

fn wave(tag: u16) -> Vec<u8> {
    let mut data = b"RIFF".to_vec();
    data.extend(40u32.to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    data.extend(tag.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(8000u32.to_le_bytes());
    data.extend(16000u32.to_le_bytes());
    data.extend(2u16.to_le_bytes());
    data.extend(16u16.to_le_bytes());
    data.extend(b"data");
    data.extend(4u32.to_le_bytes());
    data.extend([1, 2, 3, 4]);
    data
}

#[test]
fn inspect_is_opt_in_and_codecs_have_independent_raw_results() {
    let pcm = wave(1);
    let unknown = wave(0x1234);
    let bank = b"BKHD\x08\0\0\0\x01\0\0\0\x02\0\0\0";
    let f = fixture(&[
        ("audio/a.wem", &pcm),
        ("audio/b.wem", &unknown),
        ("audio/c.bnk", bank),
    ]);
    let plain = f.run(&["inspect", "audio/a.wem"], 0);
    assert!(plain["result"].get("audio").is_none());
    let sound = f.run(&["inspect", "audio/a.wem", "--sound"], 0);
    let info = &sound["result"]["audio"];
    assert_eq!(info["container"], "wem");
    assert_eq!(info["codec"], "pcm");
    assert_eq!(info["channels"], 1);
    assert_eq!(info["sample_rate"], 8000);
    assert_eq!(info["sample_count"], 2);
    assert_eq!(info["can_decode"], true);
    assert_eq!(sound["result"]["verified_marked_pages"], 0);
    let bank_info = f.run(&["inspect", "--sound", "audio/c.bnk"], 0);
    assert_eq!(bank_info["result"]["audio"]["media_count"], 0);
    for format in ["wav", "flac"] {
        let response = f.run(
            &[
                "extract",
                "--category",
                "audio",
                "--sound",
                format,
                "--raw",
                "-o",
                format,
            ],
            5,
        );
        let result = &response["result"];
        assert_eq!(response["error"]["code"], "partial_failure");
        assert_eq!(result["failed"], 2);
        assert_eq!(result["written"], 4);
        let items = &result["items"];
        assert_eq!(items[0]["kind"], "sound");
        assert_eq!(items[0]["format"], format);
        assert_eq!(&items[0]["audio"], info);
        let data = bytes(&items[0]);
        if format == "wav" {
            assert_eq!(data, pcm);
        } else {
            assert!(data.starts_with(b"fLaC") && data.len() > 42);
        }
        for (i, source) in [pcm.as_slice(), unknown.as_slice(), bank]
            .into_iter()
            .enumerate()
        {
            let raw = &items[i * 2 + 1];
            assert_eq!(raw["kind"], "raw");
            assert_eq!(bytes(raw), source);
            if i != 0 {
                let item = &items[i * 2];
                assert_eq!(item["error"]["code"], "unsupported_audio_codec");
                assert_eq!(item["audio"]["can_decode"], false);
                assert!(item["output"].is_null());
                assert_eq!(item["bytes"], 0);
            }
        }
        assert_eq!(
            fs::read_dir(f.work.join(format).join("audio"))
                .unwrap()
                .count(),
            4
        );
    }
}

#[test]
fn truncated_audio_is_distinct_from_an_unsupported_codec() {
    let data = wave(1);
    let short = &data[..30];
    let f = fixture(&[("bad.wem", short)]);
    let result = f.run(&["inspect", "bad.wem", "--sound"], 4);
    assert_eq!(result["error"]["code"], "audio_truncated");
    let result = f.run(
        &["extract", "bad.wem", "--sound", "wav", "--raw", "-o", "out"],
        5,
    );
    let items = &result["result"]["items"];
    assert_eq!(items[0]["error"]["code"], "audio_truncated");
    assert_eq!(bytes(&items[1]), short);
}
