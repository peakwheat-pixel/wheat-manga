use super::pipeline_support::*;
use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::db::{
    models_pipeline::SaveGlossaryInput, repo_glossary::*, repo_regions::list_page_regions,
};
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn confirmed_during_review_used_in_first_page_and_duplicates_skipped() {
    let (_root, db, book, page) = setup_book(
        "review-terms",
        &["太郎", "東京へ", "太郎さん", "太郎", "本当", "東京へ行く"],
    );
    mark_translate_resume(&db, &book, &page);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|_, body| {
            let output = if body.contains(GLOSSARY_PROMPT_MARK) {
                serde_json::json!({"terms":[{"source":"太郎","target":"小太郎"},{"source":"太郎","target":"重复"}]})
            } else {
                serde_json::json!({"0":"错误","1":"去东京","2":"小太郎先生","3":"错误","4":"真的","5":"去东京"})
            };
            (
                200,
                None,
                serde_json::json!({"choices":[{"message":{"content":output.to_string()}}]})
                    .to_string(),
                0,
            )
        }),
    );
    let (reader, id) = (db.clone(), book.clone());
    let confirm = rt.spawn(async move {
        for _ in 0..100 {
            let items = list_glossary_terms(&reader, Some(&id)).unwrap();
            if !items.is_empty() {
                assert!(filter_confirmed_glossary(&items).is_empty());
                assert_eq!(confirm_book_auto_glossary(&reader, id).unwrap(), 1);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        panic!("未生成待确认项");
    });
    let (result, _) = run_staggered(
        &rt,
        &db,
        &Arc::new(EngineHub::new()),
        &Arc::new(AtomicBool::new(false)),
        &book,
        &llm(url),
    );
    rt.block_on(confirm).unwrap();
    assert_eq!(result.succeeded, 1);
    let requests = log.lock().unwrap();
    assert!(!requests[0].contains("image_url"));
    assert!(requests[1].contains("太郎 => 小太郎"));
    assert_eq!(
        list_page_regions(&db, &page).unwrap()[0].translated_text,
        "小太郎"
    );
}

#[test]
fn book_terms_override_global_and_blank_translation_is_rejected() {
    let (_root, db, book, _) = setup_book("book-term", &["太郎"]);
    let save = |book_id: Option<String>, target: &str| {
        upsert_glossary_term(
            &db,
            SaveGlossaryInput {
                id: None,
                book_id,
                source_term: "太郎".into(),
                target_term: target.into(),
                is_do_not_translate: false,
                note: None,
            },
        )
    };
    assert!(save(None, " ").is_err());
    save(None, "全局").unwrap();
    save(Some(book.clone()), "本书").unwrap();
    assert!(save(Some(book.clone()), "重复").is_err());
    let list = filter_confirmed_glossary(&list_glossary_terms(&db, Some(&book)).unwrap());
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].target_term, "本书");
}
