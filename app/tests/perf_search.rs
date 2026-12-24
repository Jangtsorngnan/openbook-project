//! Ignored, deterministic release microbenchmark of the real exact search engine.
//! Run separately from correctness CI: cargo test --release --test perf_search -- --ignored --nocapture --test-threads=1
use openbook_server::{catalog::{ExactSearchEngine, ExactSearchField}, store::BookSummary};
use serde_json::json;
use std::{hint::black_box, path::PathBuf, time::Instant};

fn rss_kib(field: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    text.lines().find_map(|line| line.strip_prefix(field).and_then(|s| s.split_whitespace().next()?.parse().ok()))
}
fn stats(mut times: Vec<f64>) -> serde_json::Value {
    times.sort_by(f64::total_cmp);
    let rank = |p: f64| times[((times.len() as f64*p).ceil() as usize).saturating_sub(1)];
    json!({"samples":times.len(), "p50_ms":rank(0.50), "p95_ms":rank(0.95), "max_ms":times.last()})
}
fn summary(i: usize) -> BookSummary {
    BookSummary {
        id: format!("synthetic-book-{i:06}"), title: format!("哲学研究 volume {i:06}"),
        author: format!("作者{:04}", i % 1000), isbn: String::new(), edition:"V1".into(), editions:vec!["V1".into()],
        public:true, start:"C001".into(), color:0, count:1, cover:false, local:false,
        tags:vec![], public_tags:vec![format!("category{:03}", i%100)], public_source:"synthetic".into(),
        direct_view:false, languages:Default::default()
    }
}
#[test]
#[ignore = "Opt-in performance measurement, not a correctness timing gate"]
fn metadata_search_scales() {
    let engine=ExactSearchEngine::new();
    for n in [100usize, 1_000, 10_000, 100_000] {
        let rss_before=rss_kib("VmRSS:");
        let start=Instant::now();
        // Deliberately no fake on-disk books. Title/author/tag modes never read content.
        let books:Vec<_>=(0..n).map(|i|(PathBuf::from(format!("not-on-disk/{i}")),summary(i))).collect();
        let setup_ms=start.elapsed().as_secs_f64()*1000.;
        let resident=rss_kib("VmRSS:");
        for (field,q,expected) in [
            (ExactSearchField::Title,format!("volume {:06}",n-1),1),
            (ExactSearchField::Author,"作者0007".into(),(n-1-7)/1000+1),
            (ExactSearchField::Tag,"category007".into(),(n-1-7)/100+1),
            (ExactSearchField::Title,"absent phrase 1234567".into(),0),
        ] {
            let run=||engine.search(black_box(&books),black_box(&q),field,&[],None,Some(30));
            let now=Instant::now();let first=run();let first_ms=now.elapsed().as_secs_f64()*1000.;
            assert_eq!(first.total_books,expected);drop(first);
            let mut times=Vec::new();
            for _ in 0..31 {let tick=Instant::now();let result=run();times.push(tick.elapsed().as_secs_f64()*1000.);assert_eq!(result.total_books,expected);black_box(result);}
            println!("{}",json!({"layer":"exact-engine-metadata", "books":n,"field":field.as_str(),"query":q,"expected_matches":expected,"setup_ms":setup_ms,"first_ms":first_ms,"warm":stats(times),"rss_before_kib":rss_before,"rss_after_setup_kib":resident,"rss_after_kib":rss_kib("VmRSS:"),"process_hwm_kib":rss_kib("VmHWM:")}));
        }
        drop(books);
    }
}
