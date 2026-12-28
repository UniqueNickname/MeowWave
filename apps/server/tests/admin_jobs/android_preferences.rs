use super::*;

async fn android_token(router: &Router, username: &str, password: &str) -> String {
    let (status, account) = call_key(router, Method::POST, "/v1/auth/login", None, None,
        Some(&json!({"username":username,"password":password,"device":{"id":Uuid::new_v4(),"name":"Synthetic Android","platform":"android","installation_id":Uuid::new_v4()}}))).await;
    assert_eq!(status, StatusCode::OK);
    account["access_token"].as_str().unwrap().to_owned()
}

async fn recording(database: &SqlitePool) -> Uuid {
    let recording = Uuid::new_v4();
    sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision,duration_ms) VALUES (?,'Synthetic track','synthetic track','studio',0,1,1000)")
        .bind(recording.to_string()).execute(database).await.unwrap();
    sqlx::query("INSERT INTO recording_sources (id,recording_id,provider,external_key) VALUES (?,?,'youtube',?),(?,?,'soundcloud',?)")
        .bind(Uuid::new_v4().to_string()).bind(recording.to_string()).bind(&recording.to_string()[..11])
        .bind(Uuid::new_v4().to_string()).bind(recording.to_string()).bind((recording.as_u128() as u64).max(1).to_string()).execute(database).await.unwrap();
    recording
}

#[tokio::test]
async fn android_request_keeps_first_job_preferences_and_is_scoped() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let first = android_token(&router, "Владелец", PASSWORD).await;
    create_user(&router, &owner, "AndroidListener").await;
    let second = android_token(
        &router,
        "AndroidListener",
        "a replacement synthetic password",
    )
    .await;
    let track = recording(&database).await;
    let path = format!("/v1/storage/download-requests/{track}");
    let op_id = Uuid::new_v4();
    let request = json!({"operation_id":op_id,"source_preferences":["soundcloud","youtube"]});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            &path,
            Some(&owner),
            None,
            Some(&request)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for input in [
        json!({"operation_id":op_id,"source_preferences":["youtube","youtube"]}),
        json!({"operation_id":op_id,"source_preferences":["unknown"]}),
        json!({"operation_id":op_id,"action":"improve_quality"}),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::POST,
                &path,
                Some(&first),
                None,
                Some(&input)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let admitted = call_key(
        &router,
        Method::POST,
        &path,
        Some(&first),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(admitted.0, StatusCode::OK);
    assert_eq!(
        admitted.1,
        json!({"accepted":true,"status":"queued","source_preferences":["soundcloud","youtube"]})
    );
    let duplicate = call_key(
        &router,
        Method::POST,
        &path,
        Some(&first),
        None,
        Some(&request),
    )
    .await;
    assert_eq!(duplicate, admitted);
    let changed = json!({"operation_id":op_id,"source_preferences":["youtube"]});
    assert_eq!(
        call_key(
            &router,
            Method::POST,
            &path,
            Some(&first),
            None,
            Some(&changed)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let status_path = format!("/v1/storage/downloads/{op_id}");
    let (_, private_status) = call_key(
        &router,
        Method::GET,
        &status_path,
        Some(&second),
        None,
        None,
    )
    .await;
    assert!(private_status["job"].is_null());
    let independent = json!({"operation_id":Uuid::new_v4(),"source_preferences":["youtube"]});
    let merged = call_key(
        &router,
        Method::POST,
        &path,
        Some(&second),
        None,
        Some(&independent),
    )
    .await;
    assert_eq!(merged, admitted);
    let rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT kind,source_preferences FROM storage_jobs WHERE recording_id=?")
            .bind(track.to_string())
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![(
            "resolve".into(),
            Some("[\"soundcloud\",\"youtube\"]".into())
        )]
    );
    let (status, live_policy) = call_key(
        &router,
        Method::GET,
        "/v1/storage/download-source-policy",
        Some(&first),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rules = live_policy["rules"].as_array().unwrap();
    assert!(!rules.is_empty());
    assert!(rules.iter().all(|rule| rule["operation"] == "download"));

    let job: String = sqlx::query_scalar("SELECT id FROM storage_jobs WHERE recording_id=?")
        .bind(track.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    let (status, _) = call_key(
        &router,
        Method::POST,
        "/v1/admin/storage/jobs/cancel",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"job_id":job})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for (operation, expected) in [
        (independent["operation_id"].clone(), 0),
        (json!(Uuid::new_v4()), 1),
    ] {
        let (status, _) = call_key(
            &router,
            Method::POST,
            &path,
            Some(&second),
            None,
            Some(&json!({"operation_id":operation,"source_preferences":["youtube"]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let queued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM storage_jobs WHERE recording_id=? AND status='queued'
             AND source_preferences='[\"youtube\"]'",
        )
        .bind(track.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
        assert_eq!(queued, expected);
    }
}

#[tokio::test]
async fn worker_claim_and_describe_respect_requested_provider_and_empty_list() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let phone = android_token(&router, "Владелец", PASSWORD).await;
    let builtin = paired_node(
        &router,
        &owner,
        Uuid::new_v4(),
        "https://storage.local",
        None,
        None,
    )
    .await;
    let youtube = paired_node(
        &router,
        &owner,
        Uuid::new_v4(),
        "https://youtube-worker.local",
        Some("external"),
        None,
    )
    .await;
    let soundcloud = paired_node(
        &router,
        &owner,
        Uuid::new_v4(),
        "https://soundcloud-worker.local",
        Some("external"),
        None,
    )
    .await;
    policy(&database, 2, 1).await;
    assert_eq!(beat(&router, &builtin, 1, None).await, StatusCode::OK);
    assert_eq!(
        beat(&router, &youtube, 1, Some(worker_capabilities())).await,
        StatusCode::OK
    );
    assert_eq!(
        beat(
            &router,
            &soundcloud,
            1,
            Some(json!({"ffprobe":true,"ytdlp":true,"sources":["soundcloud"]}))
        )
        .await,
        StatusCode::OK
    );
    for sources in [json!([]), json!(["soundcloud"])] {
        let track = recording(&database).await;
        let (_, reply) = call_key(
            &router,
            Method::POST,
            &format!("/v1/storage/download-requests/{track}"),
            Some(&phone),
            None,
            Some(&json!({"operation_id":Uuid::new_v4(),"source_preferences":sources})),
        )
        .await;
        assert_eq!(reply["source_preferences"], sources);
    }
    let body = json!({"generation":1,"policy_revision":2});
    let (status, wrong) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&youtube),
        None,
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(wrong["job"].is_null());
    let (status, claim) = call_key(
        &router,
        Method::POST,
        "/v1/storage/download/claim",
        Some(&soundcloud),
        None,
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lease = json!({"generation":1,"policy_revision":2,"job_id":claim["job"]["id"],"fence":claim["job"]["fence"]});
    let (status, description) = call_key(
        &router,
        Method::POST,
        "/v1/storage/jobs/describe",
        Some(&soundcloud),
        None,
        Some(&lease),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(description["source_preferences"], json!(["soundcloud"]));
    let sources = description["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["provider"], "soundcloud");
    let empty: (i64, Option<String>) =
        sqlx::query_as("SELECT attempt,error_code FROM storage_jobs WHERE source_preferences='[]'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(empty, (0, Some("WAITING_FOR_SOURCE".into())));
}

#[tokio::test]
async fn empty_preference_does_not_veto_later_explicit_request() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let phone = android_token(&router, "Владелец", PASSWORD).await;
    let track = recording(&database).await;
    let path = format!("/v1/storage/download-requests/{track}");
    for list in [json!([]), json!(["soundcloud"])] {
        let (_, reply) = call_key(
            &router,
            Method::POST,
            &path,
            Some(&phone),
            None,
            Some(&json!({"operation_id":Uuid::new_v4(),"source_preferences":list})),
        )
        .await;
        assert_eq!(reply["source_preferences"], list);
    }
    let jobs: Vec<(String,Option<String>,Option<String>)> = sqlx::query_as("SELECT status,source_preferences,error_code FROM storage_jobs WHERE recording_id=? ORDER BY CASE status WHEN 'cancelled' THEN 0 ELSE 1 END")
        .bind(track.to_string()).fetch_all(&database).await.unwrap();
    assert_eq!(
        jobs,
        vec![
            (
                "cancelled".into(),
                Some("[]".into()),
                Some("SOURCE_PREFERENCE_SUPERSEDED".into())
            ),
            ("queued".into(), Some("[\"soundcloud\"]".into()), None)
        ]
    );
    // Desktop's subsequent default request must join the viable active job.
    let (_,response)=call_key(&router,Method::POST,"/v1/sync/push",Some(&owner),None,Some(&json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":1,"kind":"storage_audio","entity_id":track,"payload":{"action":"explicit"}}]}))).await;
    assert!(matches!(
        response["receipts"][0]["status"].as_str(),
        Some("applied" | "duplicate")
    ));
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE recording_id=? AND status='queued'",
    )
    .bind(track.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn previously_disabled_sources_also_cannot_veto_admitted_download() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let phone = android_token(&router, "Владелец", PASSWORD).await;
    let (status,_)=call_key(&router,Method::PUT,"/v1/admin/source-policy",Some(&owner),Some(Uuid::new_v4()),Some(&json!({"version":1,"rules":[{"operation":"download","source":"youtube","enabled":false,"priority":0}]}))).await;
    assert_eq!(status, StatusCode::OK);
    let track = recording(&database).await;
    let path = format!("/v1/storage/download-requests/{track}");
    for list in [json!(["youtube"]), json!(["soundcloud", "youtube"])] {
        let (_, reply) = call_key(
            &router,
            Method::POST,
            &path,
            Some(&phone),
            None,
            Some(&json!({"operation_id":Uuid::new_v4(),"source_preferences":list})),
        )
        .await;
        assert_eq!(reply["source_preferences"], list);
    }
    let active: Option<String> = sqlx::query_scalar(
        "SELECT source_preferences FROM storage_jobs WHERE recording_id=? AND status='queued'",
    )
    .bind(track.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(active.as_deref(), Some("[\"soundcloud\",\"youtube\"]"));
    let (status, policy) = call_key(
        &router,
        Method::GET,
        "/v1/storage/download-source-policy",
        Some(&phone),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rule = policy["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["source"] == "youtube")
        .unwrap();
    assert_eq!(rule["enabled"], false);
}
