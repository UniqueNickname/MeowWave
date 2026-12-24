use super::*;

#[tokio::test]
async fn background_artwork_jobs_share_a_verified_variant_without_replacing_originals() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "Background listener").await;
    let login = login(
        &app,
        "Background listener",
        "a replacement synthetic password",
    )
    .await;
    let listener = login["access_token"].as_str().unwrap();
    let (status,android_login)=call_key(&app,Method::POST,"/v1/auth/login",None,None,Some(&json!({"username":"Background listener","password":"a replacement synthetic password","device":{"id":Uuid::new_v4(),"name":"Android lookup only","platform":"android","installation_id":Uuid::new_v4()}}))).await;
    assert_eq!(status, StatusCode::OK, "{android_login}");
    let phone = android_login["access_token"].as_str().unwrap();
    let source = "1".repeat(64);
    let result = "2".repeat(64);
    let demand = json!({"source_digest":source,"size_bytes":120});
    let request = "/v1/storage/background-artwork/request";
    let claim = "/v1/storage/background-artwork/claim";
    let queue = "/v1/storage/background-artwork/queue";
    let complete = "/v1/storage/background-artwork/complete";
    let lookup = json!({"source_digest":"0".repeat(64),"size_bytes":120,"lookup_only":true});
    let (status, response) = call_key(
        &app,
        Method::POST,
        request,
        Some(listener),
        None,
        Some(&lookup),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(response["grant"].is_null() && response["upload"].is_null());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM background_artwork_requests")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        call_key(&app, Method::GET, queue, None, None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (_, empty) = call_key(&app, Method::GET, queue, Some(listener), None, None).await;
    assert_eq!(empty, json!({"total":0,"ready":0,"active":0,"items":[]}));
    let (status, phone_miss) = call_key(
        &app,
        Method::POST,
        request,
        Some(phone),
        None,
        Some(&demand),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{phone_miss}");
    assert_eq!(phone_miss["state"], "lookup_miss");
    assert!(phone_miss["grant"].is_null() && phone_miss["upload"].is_null());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM background_artwork_requests")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    let owner_demand = json!({"source_digest":"3".repeat(64),"size_bytes":120});
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            request,
            Some(&owner),
            None,
            Some(&owner_demand)
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, missing) = call_key(
        &app,
        Method::POST,
        request,
        Some(listener),
        None,
        Some(&demand),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{missing}");
    assert!(missing["grant"].is_null() && missing["upload"].is_null());
    assert_eq!(missing["state"], "storage_unavailable");
    let (_, current) = call_key(&app, Method::GET, queue, Some(listener), None, None).await;
    assert_eq!(current["total"], 1);
    assert_eq!(current["items"][0]["phase"], "waiting_original");
    assert_eq!(current["items"][0]["source_digest"], source);
    assert_eq!(current["items"][0].as_object().unwrap().len(), 3);
    assert_eq!(
        call_key(&app, Method::GET, queue, Some(&owner), None, None)
            .await
            .1["total"],
        2
    );
    assert_eq!(
        call_key(&app, Method::POST, claim, Some(listener), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    let node = Uuid::new_v4();
    let (_, pairing) = call_key(
        &app,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id":node,"endpoint":"https://storage.example"})),
    )
    .await;
    let (status, paired) = call_key(
        &app,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id":node,"token":pairing["token"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paired}");
    let storage = paired["credential"].as_str().unwrap();
    let (status, body) = call_key(
        &app,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(storage),
        None,
        Some(&json!({"generation":1,"disk_total_bytes":10000000,"disk_free_bytes":9000000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, upload) = call_key(
        &app,
        Method::POST,
        request,
        Some(listener),
        None,
        Some(&demand),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    assert_eq!(upload["state"], "needs_original");
    let source_proof = json!({"claim":{"generation":1,"ticket":upload["upload"]["ticket"]},"mime_type":"image/png","width":512,"height":512});
    for _ in 0..2 {
        let (status, body) = call_key(
            &app,
            Method::POST,
            complete,
            Some(storage),
            None,
            Some(&source_proof),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (_, current) = call_key(&app, Method::GET, queue, Some(listener), None, None).await;
    assert_eq!(current["items"][0]["phase"], "queued");
    let (status, claimed) = call_key(&app, Method::POST, claim, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["job"]["source_digest"], source);
    assert_eq!(claimed["job"]["grant"]["object_key"], source);
    let (_, current) = call_key(&app, Method::GET, queue, Some(listener), None, None).await;
    assert_eq!(current["active"], 1);
    assert_eq!(current["items"][0]["phase"], "processing");
    let original_read =
        json!({"generation":1,"object_key":source,"ticket":claimed["job"]["grant"]["ticket"]});
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            "/v1/storage/read/authorize",
            Some(storage),
            None,
            Some(&original_read)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(
        call_key(&app, Method::POST, claim, Some(&owner), None, None)
            .await
            .1["job"]
            .is_null()
    );

    let result_input = json!({"source_digest":source,"digest":result,"size_bytes":500,"lease_until":claimed["job"]["lease_until"]});
    let ticket_path = "/v1/storage/background-artwork/result-ticket";
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            ticket_path,
            Some(listener),
            None,
            Some(&result_input)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, ticket) = call_key(
        &app,
        Method::POST,
        ticket_path,
        Some(&owner),
        None,
        Some(&result_input),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ticket}");
    let proof = json!({"claim":{"generation":1,"ticket":ticket["upload"]["ticket"]},"mime_type":"image/webp","width":2048,"height":2048});
    let (status, body) = call_key(
        &app,
        Method::POST,
        complete,
        Some(storage),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, available) = call_key(
        &app,
        Method::POST,
        request,
        Some(listener),
        None,
        Some(&demand),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{available}");
    assert_eq!(available["grant"]["object_key"], result);
    assert_eq!(available["state"], "ready");
    assert!(available["upload"].is_null());
    let (status, phone_ready) = call_key(
        &app,
        Method::POST,
        request,
        Some(phone),
        None,
        Some(&demand),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{phone_ready}");
    assert_eq!(phone_ready["grant"]["object_key"], result);
    assert!(phone_ready["upload"].is_null());
    let (_, current) = call_key(&app, Method::GET, queue, Some(listener), None, None).await;
    assert_eq!(current["ready"], 1);
    assert_eq!(current["active"], 0);
    assert_eq!(current["items"][0]["phase"], "ready");
    let read = json!({"generation":1,"object_key":result,"ticket":available["grant"]["ticket"]});
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            "/v1/storage/read/authorize",
            Some(storage),
            None,
            Some(&read)
        )
        .await
        .0,
        StatusCode::OK
    );
    let variants: Vec<(String, String)> = sqlx::query_as(
        "SELECT variant,object_key FROM background_artwork_objects ORDER BY variant",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        variants,
        vec![("original".into(), source), ("upscaled".into(), result)]
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artwork_assets")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    assert!(
        call_key(&app, Method::POST, claim, Some(&owner), None, None)
            .await
            .1["job"]
            .is_null()
    );
}
