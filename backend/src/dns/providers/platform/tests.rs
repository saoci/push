use super::*;
use crate::dns::transport::test::{Capture, fixture};
use std::collections::BTreeMap;

fn credentials(fields: &[(&str, &str)]) -> Credentials {
    fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn ok(data: Value) -> (u16, String) {
    (200, data.to_string())
}

fn body(req: &Capture) -> Value {
    serde_json::from_str(&req.body).unwrap()
}

fn form(req: &Capture) -> BTreeMap<String, String> {
    serde_urlencoded::from_str(&req.body).unwrap()
}

fn query(req: &Capture) -> BTreeMap<String, String> {
    serde_urlencoded::from_str(req.uri.split_once('?').unwrap().1).unwrap()
}

fn update<'a>(before: &'a Record, after: &'a Record) -> Change<'a> {
    Change::Update { before, after }
}

fn flip(r: &Record) -> Record {
    Record {
        enabled: !r.enabled,
        ..r.clone()
    }
}

async fn load(p: &dyn Provider, c: &Client) -> (Zone, Listing) {
    let mut zones = p.zones(c).await.unwrap();
    let z = zones.remove(0);
    assert_eq!(z.name, "example.com");
    let list = p.records(c, &z).await.unwrap();
    assert!(!list.records.is_empty());
    (z, list)
}

#[tokio::test]
async fn cloudflare_uses_paged_scoped_requests_and_never_renames_paused_hosts() {
    let p = cloudflare::Cloudflare;
    assert!(!p.spec().status);
    let receipt = ok(json!({"success":true,"result":{"id":"rid"}}));
    let (c,f)=fixture(credentials(&[("token","cf-secret")]),vec![
        ok(json!({"success":true,"result_info":{"page":1,"total_count":2},"result":[{"id":"zone_1","name":"example.com"}]})),
        ok(json!({"success":true,"result_info":{"page":2,"total_count":2},"result":[{"id":"zone_2","name":"example.net"}]})),
        ok(json!({"success":true,"result_info":{"total_count":3},"result":[
             {"name":"www_pause.example.com","id":"rid","type":"A","ttl":1,"proxied":true,"content":"192.0.2.1","comment":"运维","tags":["unrelated"]},
             {"name":"example.com","id":"tt","type":"TXT","ttl":600,"content":"\"one\" \"two\""},
             {"name":"_srv._tcp.example.com","id":"sr","type":"SRV","ttl":120,"data":{"priority":5,"weight":10,"port":80,"target":"server.test"}}
        ]})),
        receipt.clone(),receipt.clone(),receipt,
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert!(before.enabled && before.proxied);
    assert_eq!(before.name, "www_pause");
    assert_eq!(before.ttl, 0);
    assert_eq!(list.records[1].value, "onetwo");
    assert_eq!(list.records[1].name, "@");
    assert_eq!(list.records[2].value, "5 10 80 server.test");
    let after = Record {
        value: "192.0.2.2".into(),
        ..before.clone()
    };
    let caa = Record {
        kind: "CAA".into(),
        value: "0 issue \"issuer.test; x=y\"".into(),
        ..Default::default()
    };
    assert!(matches!(
        p.apply(&c, &z, &list, update(before, &flip(before))).await,
        Err(DnsError::Invalid(_))
    ));
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Create(&caa)).await.unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(query(&sent[1])["page"], "2");
    assert_eq!(sent[2].headers["authorization"], "Bearer cf-secret");
    assert_eq!(sent[3].method, "PATCH");
    assert_eq!(sent[3].uri, "/client/v4/zones/zone_1/dns_records/rid");
    assert_eq!(
        body(&sent[3]),
        json!({"name":"www_pause.example.com","type":"A","content":"192.0.2.2","ttl":1,"proxied":true,"comment":"运维"})
    );
    assert_eq!(
        body(&sent[4])["data"],
        json!({"flags":0,"tag":"issue","value":"issuer.test; x=y"})
    );
    assert_eq!(sent[5].method, "DELETE");
    assert!(sent[5].body.is_empty());
}

#[tokio::test]
async fn cloudflare_global_key_and_proxied_ttl_guards() {
    let p = cloudflare::Cloudflare;
    let (c, f) = fixture(
        credentials(&[("email", "admin@example.com"), ("token", "global")]),
        vec![
            ok(json!({"success":true,"result":{"id":"new"}})),
            ok(json!({"success":false,"errors":[{"message":"global"}]})),
        ],
    )
    .await;
    let z = Zone::new("z", "example.com");
    let list = Listing::default();
    let r = Record {
        kind: "TXT".into(),
        value: "space \"quote\"".into(),
        ..Default::default()
    };
    p.apply(&c, &z, &list, Change::Create(&r)).await.unwrap();
    let invalid = Record {
        proxied: true,
        ..Record::default()
    };
    assert!(matches!(
        p.apply(&c, &z, &list, Change::Create(&invalid)).await,
        Err(DnsError::Invalid(_))
    ));
    assert_eq!(p.zones(&c).await.unwrap_err(), REJECTED);
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent[0].headers["x-auth-email"], "admin@example.com");
    assert_eq!(sent[0].headers["x-auth-key"], "global");
    assert_eq!(body(&sent[0])["content"], "\"space \\\"quote\\\"\"");
    assert_eq!(sent.len(), 2);
}

#[tokio::test]
async fn dnsla_keeps_long_ids_and_separates_status_from_data() {
    let p = dnsla::DnsLa;
    let receipt = ok(json!({"code":200}));
    let (c,f)=fixture(credentials(&[("api_id","id"),("api_secret","key")]),vec![
        ok(json!({"code":200,"data":{"total":1,"results":[{"id":"12345","displayDomain":"example.com."}]}})),
        ok(json!({"code":200,"data":{"total":1,"results":[{"host":"www","id":88776655443322119_u64,"disable":false,"type":28,"lineId":"11770011002233009","ttl":180,"weight":50,"data":"2001:db8::7"}]}})),
        ok(json!({"code":200,"data":[{"id":"11770011002233009","value":"电信"},{"id":"0","value":"默认"}]})),
        ok(json!({"code":200,"data":{"minTTL":120}})),
        receipt.clone(),receipt.clone(),ok(json!({"code":200,"data":{"id":"2"}})),receipt
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(before.kind, "AAAA");
    assert_eq!(before.weight, Some(50));
    assert_eq!(before.id, "88776655443322119");
    assert_eq!(list.min_ttl, Some(120));
    assert!(list.lines[0].id.is_empty());
    let after = Record {
        value: "2001:db8::8".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, update(before, &flip(before)))
        .await
        .unwrap();
    let mx = Record {
        kind: "MX".into(),
        value: "mx.test".into(),
        priority: Some(10),
        ..Record::default()
    };
    p.apply(&c, &z, &list, Change::Create(&mx)).await.unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent[0].headers["authorization"], "Basic aWQ6a2V5");
    assert_eq!(sent[3].uri, "/api/dnsMeasures?id=12345");
    assert_eq!(sent[4].method, "PUT");
    assert_eq!(body(&sent[4])["lineId"], "11770011002233009");
    assert_eq!(sent[5].uri, "/api/recordDisable");
    assert_eq!(
        body(&sent[5]),
        json!({"disable":true,"id":"88776655443322119"})
    );
    assert_eq!(body(&sent[6])["preference"], 10);
    assert_eq!(body(&sent[6])["type"], 15);
    assert_eq!(sent[7].method, "DELETE");
    assert_eq!(query(&sent[7])["id"], "88776655443322119");
}

#[tokio::test]
async fn west_signs_timestamp_and_rejects_unsupported_modifications() {
    let p = west::West;
    let receipt = ok(json!({"result":200}));
    let (c,f)=fixture(credentials(&[("username","user"),("api_password","password")]),vec![
        ok(json!({"result":200,"data":{"total":1,"items":[{"domain":"example.com"}]}})),
        ok(json!({"result":200,"data":{"total":"1","items":[{"id":"22","item":"@","type":"MX","level":12,"ttl":600,"line":"LCNC","pause":"1","value":"mx.example.com"}]}})),
        receipt.clone(),receipt.clone(),receipt.clone(),receipt
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(before.priority, Some(12));
    assert!(!before.enabled);
    let after = Record {
        ttl: 180,
        ..before.clone()
    };
    let invalid = Record {
        name: "new-host".into(),
        ..before.clone()
    };
    assert!(matches!(
        p.apply(&c, &z, &list, update(before, &invalid)).await,
        Err(DnsError::Invalid(_))
    ));
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, update(before, &flip(before)))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Create(&after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent[0].method, "GET");
    let signed = query(&sent[0]);
    assert_eq!(signed["time"].len(), 13);
    assert_eq!(
        signed["token"],
        legacy_md5(&format!("userpassword{}", signed["time"]))
    );
    assert!(!sent[0].uri.contains("password"));
    assert_eq!(sent[1].method, "POST");
    assert_eq!(form(&sent[2])["ttl"], "180");
    assert_eq!(query(&sent[2])["act"], "moddnsrecord");
    assert_eq!(query(&sent[3])["act"], "pause");
    assert_eq!(form(&sent[3])["val"], "0");
    assert_eq!(form(&sent[4])["level"], "12");
    assert_eq!(query(&sent[5])["act"], "deldnsrecord");
}

#[tokio::test]
async fn bt_signs_transmitted_bytes_and_addresses_external_domain_namespace() {
    let p = bt::Bt;
    let receipt = ok(json!({"code":0}));
    let (c,f)=fixture(credentials(&[("account_id","a"),("access_key","kid"),("secret_key","secret")]),vec![
        ok(json!({"code":0,"data":{"total":1,"data":[{"local_id":75,"domain_type":2,"full_domain":"example.com","record_count":1}]}})),
        ok(json!({"code":0,"data":{"count":1,"data":[{"record_id":80,"record":"www","type":"A","TTL":600,"MX":5,"state":0,"value":"192.0.2.1","viewID":3,"remark":"甲"}]}})),
        ok(json!({"code":0,"data":[{"name":"区域","viewId":1,"free":true,"children":[{"name":"安徽","free":true,"viewId":3}]}]})),
        receipt.clone(),receipt.clone(),receipt.clone(),receipt
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(z.id, "75|2");
    assert_eq!(before.priority, None);
    assert_eq!(before.weight, Some(5));
    assert_eq!(list.lines[0].id, "0");
    assert_eq!(list.lines[2].name, "安徽");
    let after = Record {
        remark: "乙".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, update(before, &flip(before)))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Create(&after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    let req = &sent[3];
    assert_eq!(req.headers["x-access-key"], "kid");
    let time = req.headers["x-timestamp"].to_str().unwrap();
    let canonical = format!("a\n{time}\nPOST\n/api/v1/dns/record/update\n{}", req.body);
    assert_eq!(
        req.headers["x-signature"],
        hex::encode(hmac256("secret", canonical))
    );
    assert_eq!(body(req)["view_id"], 3);
    assert_eq!(body(req)["remark"], "乙");
    assert_eq!(sent[4].uri, "/api/v1/dns/record/pause");
    assert_eq!(body(&sent[5])["mx"], 5);
    assert_eq!(
        body(&sent[6]),
        json!({"domain_id":75,"domain_type":2,"record_id":80})
    );
}

#[tokio::test]
async fn namesilo_encodes_relative_hosts_and_accepts_replacement_ids() {
    let p = namesilo::NameSilo;
    let (c,f)=fixture(credentials(&[("api_key","name+api")]),vec![
        ok(json!({"reply":{"code":300,"domains":[{"domain":"example.com"}],"pager":{"total":1}}})),
        ok(json!({"reply":{"code":300,"resource_record":[{"record_id":"orig","type":"MX","host":"example.com","ttl":"7207","distance":"20","value":"mail.test"}]}})),
        ok(json!({"reply":{"code":"300","record_id":"replaced"}})),
        ok(json!({"reply":{"code":300,"record_id":"new"}})),
        ok(json!({"reply":{"code":300}}))
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(before.name, "@");
    assert_eq!(before.ttl, 7207);
    assert_eq!(before.priority, Some(20));
    let after = Record {
        value: "mx.test".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    let caa = Record {
        kind: "CAA".into(),
        name: "www".into(),
        value: "0 issue \"example.org\"".into(),
        ..Record::default()
    };
    p.apply(&c, &z, &list, Change::Create(&caa)).await.unwrap();
    p.apply(
        &c,
        &z,
        &list,
        Change::Delete(&Record {
            id: "replaced".into(),
            ..after
        }),
    )
    .await
    .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(query(&sent[0])["key"], "name+api");
    assert_eq!(query(&sent[2])["rrhost"], "");
    assert_eq!(query(&sent[2])["rrdistance"], "20");
    assert_eq!(query(&sent[2])["rrid"], "orig");
    assert_eq!(query(&sent[3])["rrvalue"], "0:issue:example.org");
    assert_eq!(query(&sent[3])["rrhost"], "www");
    assert_eq!(query(&sent[4])["rrid"], "replaced");
}

#[tokio::test]
async fn namesilo_accepts_legacy_domains_and_rejects_missing_update_receipts() {
    let p = namesilo::NameSilo;
    let (c, _f) = fixture(
        credentials(&[("api_key", "key")]),
        vec![
            ok(json!({"reply":{"code":300,"domains":{"domain":["example.com","example.org"]}}})),
            ok(json!({"reply":{"code":300}})),
        ],
    )
    .await;
    let zones = p.zones(&c).await.unwrap();
    assert_eq!(zones.len(), 2);
    assert_eq!(
        p.apply(
            &c,
            &zones[0],
            &Listing::default(),
            Change::Create(&Record {
                value: "192.0.2.3".into(),
                ..Default::default()
            })
        )
        .await
        .unwrap_err(),
        BAD_REPLY
    );
}

#[tokio::test]
async fn dynv6_handles_single_records_fqdn_targets_and_204_delete() {
    let p = dynv6::Dynv6;
    let (c,f)=fixture(credentials(&[("token","v6")]),vec![
        ok(json!([{"id":30,"name":"example.com"}])),
        ok(json!({"zoneID":30,"id":40,"name":"www.example.com.","type":"CNAME","data":"old.test."})),
        ok(json!({"id":40})),
        ok(json!({"id":41})),
        (204,String::new())
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(before.ttl, 0);
    assert_eq!(before.name, "www");
    assert_eq!(before.value, "old.test");
    let after = Record {
        value: "new.test".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    let srv = Record {
        kind: "SRV".into(),
        ttl: 0,
        value: "12 14 443 srv.test".into(),
        name: "_web._tcp".into(),
        ..Default::default()
    };
    p.apply(&c, &z, &list, Change::Create(&srv)).await.unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent[0].headers["authorization"], "Bearer v6");
    assert_eq!(sent[2].method, "PATCH");
    assert_eq!(sent[2].uri, "/api/v2/zones/30/records/40");
    assert_eq!(
        body(&sent[2]),
        json!({"type":"CNAME","name":"www","data":"new.test."})
    );
    assert_eq!(
        body(&sent[3]),
        json!({"name":"_web._tcp","type":"SRV","priority":12,"weight":14,"port":443,"data":"srv.test."})
    );
    assert_eq!(sent[4].method, "DELETE");
}

#[tokio::test]
async fn goedge_reuses_operation_token_and_preserves_multiline_records() {
    let p = goedge::GoEdge;
    let empty = ok(json!({"code":200,"data":{}}));
    let mut replies = vec![
        ok(json!({"code":200,"data":{"token":"temporary"}})),
        ok(json!({"code":200,"data":{"count":"1"}})),
        ok(json!({"code":200,"data":{"nsDomains":[{"id":1,"name":"example.com"}]}})),
        ok(
            json!({"code":200,"data":{"nsRecords":[{"id":7,"name":"www","value":"192.0.2.5","type":"A",
            "nsRoutes":[{"name":"线路一","code":"id:11"},{"name":"线路二","code":"id:12"}],
            "isOn":true,"weight":20,"ttl":100,"description":"值班"}]}}),
        ),
        ok(json!({"code":200,"data":{"nsRoutes":[{"code":"some_route","name":"线路三"}]}})),
    ];
    replies.extend(vec![empty.clone(); 4]);
    replies.extend([
        empty.clone(),
        empty.clone(),
        ok(json!({"code":200,"data":{"nsRecordId":8}})),
        empty,
    ]);
    let (c, f) = fixture(
        credentials(&[
            ("endpoint", "https://goedge.test/base/"),
            ("access_key_id", "key-id"),
            ("access_key", "secret"),
            ("user_type", "admin"),
            ("ns_cluster_id", "321"),
            ("user_id", "1101"),
        ]),
        replies,
    )
    .await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(list.lines[0].id, "default");
    assert!(list.lines.iter().any(|l| l.id == "some_route"));
    assert_eq!(before.line, "id:11,id:12");
    p.apply(&c, &z, &list, update(before, &flip(before)))
        .await
        .unwrap();
    let after = Record {
        value: "192.0.2.9".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Create(&after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent.len(), 13);
    assert_eq!(sent[0].uri, "/base/APIAccessTokenService/getAPIAccessToken");
    assert_eq!(body(&sent[0])["accessKey"], "secret");
    assert_eq!(body(&sent[1]), json!({"nsClusterId":321,"userId":1101}));
    assert!(
        sent[1..]
            .iter()
            .all(|req| req.headers["x-edge-access-token"] == "temporary")
    );
    assert!(sent[4..9].iter().all(|req| req.body == "{}"));
    assert_eq!(sent[9].uri, "/base/NSRecordService/updateNSRecord");
    assert_eq!(body(&sent[9])["nsRouteCodes"], json!(["id:11", "id:12"]));
    assert_eq!(body(&sent[9])["isOn"], false);
    assert_eq!(body(&sent[9])["weight"], 20);
    assert_eq!(body(&sent[10])["isOn"], true);
    assert_eq!(body(&sent[11])["description"], "值班");
    assert_eq!(body(&sent[12]), json!({"nsRecordId":7}));
}

#[tokio::test]
async fn dnsmgr_requests_no_sso_links_and_authenticates_using_signed_form() {
    let p = dnsmgr::DnsMgr;
    let receipt = ok(json!({"code":0,"msg":"ok"}));
    let (c,f)=fixture(credentials(&[("endpoint","https://gateway.test/dns/"),("uid","77"),("key","priv")]),vec![
        ok(json!({"total":1,"rows":[{"id":"2","name":"example.com","recordcount":1}]})),
        ok(json!({"code":0,"data":{"id":"2","name":"EXAMPLE.com.","recordLine":[{"id":"3","name":"电信"},{"id":"0","name":"默认"}],
        "config":{"type":"dnspod","status":true,"remark":1,"weight":true},"minTTL":90}})),
        ok(json!({"total":1,"rows":[{"RecordId":"as:5","Name":"www","Type":"A","Value":"192.0.2.5","Line":"3","Weight":1,"TTL":120,"Status":"1"}]})),
        receipt.clone(),receipt.clone(),receipt.clone(),receipt.clone(),receipt
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(list.min_ttl, Some(90));
    assert_eq!(list.lines[0].id, "0");
    let after = Record {
        value: "192.0.2.6".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, update(before, &flip(before)))
        .await
        .unwrap();
    p.apply(
        &c,
        &z,
        &list,
        update(
            before,
            &Record {
                remark: "已核对".into(),
                ..before.clone()
            },
        ),
    )
    .await
    .unwrap();
    p.apply(&c, &z, &list, Change::Create(&after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    let post = form(&sent[0]);
    assert_eq!(
        post["sign"],
        legacy_md5(&format!("77{}priv", post["timestamp"]))
    );
    assert!(!sent[0].body.contains("priv"));
    assert_eq!(form(&sent[1])["loginurl"], "0");
    assert_eq!(sent[3].uri, "/dns/api/record/update/2");
    assert_eq!(form(&sent[3])["recordid"], "as:5");
    assert_eq!(form(&sent[4])["status"], "0");
    assert_eq!(sent[5].uri, "/dns/api/record/remark/2");
    assert_eq!(sent[6].uri, "/dns/api/record/add/2");
    assert_eq!(sent[7].uri, "/dns/api/record/delete/2");
}

#[tokio::test]
async fn dnsmgr_does_not_delegate_cloudflare_rename_as_native_pause() {
    let p = dnsmgr::DnsMgr;
    let (c,f)=fixture(credentials(&[("endpoint","https://test.invalid")]),vec![
        ok(json!({"code":0,"data":{"id":3,"name":"example.com","recordLine":[{"id":"0","name":"默认"}],"config":{"type":"cloudflare","status":true}}})),
        ok(json!([{"RecordId":"54","Name":"@","Type":"A","Value":"192.0.2.1","Line":"0","TTL":1,"Status":"1"}])),
    ]).await;
    let z = Zone::new("3", "example.com");
    let list = p.records(&c, &z).await.unwrap();
    let before = &list.records[0];
    assert!(matches!(
        p.apply(&c, &z, &list, update(before, &flip(before))).await,
        Err(DnsError::Invalid(_))
    ));
    assert_eq!(f.requests.lock().unwrap().len(), 2);
}

fn html(page: &str) -> (u16, String) {
    (200, page.into())
}
const HE_DOMAINS: &str = r#"<img onclick="delete_dom(this);" value="32" name="example.com">
<a href="index.cgi?menu=edit_zone&amp;hosted_dns_zoneid=32">example.com</a>"#;

#[tokio::test]
async fn he_uses_same_origin_cookies_and_respects_empty_priority_cells() {
    let p = henet::HeNet;
    let (c,f)=fixture(credentials(&[("username","laoli"),("password","test-pass")]),vec![
        html("<form><input name='pass'></form>"),
        html(HE_DOMAINS),
        html(r#"<table>
            <tr class="dns_tr" id="61"><td>x</td><td>61</td><td>example.com.</td><td><img data="TXT"></td>
               <td>300</td><td></td><td data="&quot;hello   world&quot;">short</td></tr>
            <tr class="dns_tr" id="64"><td>x</td><td>64</td><td>mail.example.com</td><td>MX</td>
               <td>1200</td><td>5</td><td>target.example.net.</td></tr></table>"#),
        html("<div id='dns_err'>Successfully updated record.</div>"),
        html("<div class='success'>Successfully added new record</div>"),
        html("<div class='success'>Successfully removed record</div>"),
        html("<table><tr><td>Successfully removed record</td></tr></table>")
    ]).await;
    let (z, list) = load(&p, &c).await;
    let before = &list.records[0];
    assert_eq!(before.name, "@");
    assert_eq!(before.value, "hello   world");
    assert_eq!(list.records[1].priority, Some(5));
    assert_eq!(list.records[1].name, "mail");
    let after = Record {
        value: "quote & text".into(),
        ..before.clone()
    };
    p.apply(&c, &z, &list, update(before, &after))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Create(&list.records[1]))
        .await
        .unwrap();
    p.apply(&c, &z, &list, Change::Delete(before))
        .await
        .unwrap();
    assert_eq!(
        p.apply(&c, &z, &list, Change::Delete(before))
            .await
            .unwrap_err(),
        BAD_REPLY
    );
    let sent = f.requests.lock().unwrap();
    assert!(
        sent[1..]
            .iter()
            .all(|req| req.headers["cookie"] == "auth=test")
    );
    assert_eq!(form(&sent[1])["pass"], "test-pass");
    assert!(sent[2..].iter().all(|req| !req.body.contains("test-pass")));
    assert_eq!(query(&sent[2])["hosted_dns_zoneid"], "32");
    assert_eq!(form(&sent[3])["Content"], "quote & text");
    assert_eq!(form(&sent[3])["Name"], "example.com");
    assert_eq!(form(&sent[3])["hosted_dns_recordid"], "61");
    assert_eq!(form(&sent[4])["Priority"], "5");
    assert_eq!(form(&sent[5])["hosted_dns_delconfirm"], "delete");
}

#[tokio::test]
async fn auth_challenges_and_missing_tokens_prevent_writes() {
    let z = Zone::new("32", "example.com");
    let r = Record {
        id: "123".into(),
        ..Default::default()
    };
    let (c, f) = fixture(
        credentials(&[("username", "u"), ("password", "p")]),
        vec![
            html("<form></form>"),
            html("<input type='password' name='pass'>"),
        ],
    )
    .await;
    assert_eq!(
        henet::HeNet
            .apply(&c, &z, &Listing::default(), Change::Delete(&r))
            .await
            .unwrap_err(),
        DnsError::Auth
    );
    assert_eq!(f.requests.lock().unwrap().len(), 2);
    let (c, f) = fixture(
        credentials(&[("endpoint", "https://test.invalid")]),
        vec![ok(json!({"code":200,"data":{"token":""}}))],
    )
    .await;
    assert_eq!(
        goedge::GoEdge
            .apply(&c, &z, &Listing::default(), Change::Delete(&r))
            .await
            .unwrap_err(),
        BAD_REPLY
    );
    assert_eq!(f.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn malformed_or_truncated_pages_are_not_empty_zones() {
    let p = cloudflare::Cloudflare;
    let (c,_f)=fixture(Credentials::new(),vec![
        ok(json!({"success":true,"result_info":{"total_count":2},"result":[{"id":"1","name":"example.com"}]})),
        ok(json!({"success":true,"result_info":{"total_count":2},"result":[]})),
        ok(json!({"success":true,"result_info":{"total_count":MAX_ITEMS+1},"result":[]})),
        ok(json!({"code":200,"data":{"total":2,"results":[{"id":"2","displayDomain":"example.org"}]}})),
        ok(json!({"code":200,"data":{"total":1,"results":[]}})),
        (429,"sensitive".into()),
        (500,"other".into())
    ]).await;
    assert_eq!(p.zones(&c).await.unwrap_err(), BAD_REPLY);
    assert_eq!(p.zones(&c).await.unwrap_err(), TOO_MANY);
    assert_eq!(dnsla::DnsLa.zones(&c).await.unwrap_err(), BAD_REPLY);
    assert!(matches!(
        dynv6::Dynv6.zones(&c).await,
        Err(DnsError::Rejected(_))
    ));
    assert!(matches!(
        namesilo::NameSilo.zones(&c).await,
        Err(DnsError::Unknown(_))
    ));
}

#[tokio::test]
async fn invalid_remote_paths_are_rejected_without_any_request() {
    let (c, f) = fixture(
        credentials(&[("endpoint", "https://gateway.invalid")]),
        vec![],
    )
    .await;
    let z = Zone::new("..", "example.com");
    let r = Record {
        id: "../bad".into(),
        ..Default::default()
    };
    let list = Listing::default();
    for key in ["cloudflare", "dynv6", "dnsmgr", "goedge", "henet", "bt"] {
        let p = provider(key).unwrap();
        assert!(p.apply(&c, &z, &list, Change::Delete(&r)).await.is_err());
    }
    assert!(f.requests.lock().unwrap().is_empty());
}

#[test]
fn api_record_syntax_is_validated_before_encoding() {
    assert_eq!(
        srv_parts("0 12 8443 example.org.").unwrap(),
        (0, 12, 8443, "example.org.")
    );
    assert!(srv_parts("10 20 65536 target").is_err());
    assert!(srv_parts("1 2 3 target extra").is_err());
    assert_eq!(
        caa_parts("128 issuewild \"ca.test; arg=a\"").unwrap(),
        (128, "issuewild", "ca.test; arg=a")
    );
    assert!(caa_parts("0 tag \"unclosed").is_err());
    assert!(caa_parts("256 tag data").is_err());
}

#[tokio::test]
async fn dnsmgr_requires_an_explicit_success_code_for_writes() {
    let (c, f) = fixture(
        credentials(&[("endpoint", "https://gateway.test/dns/")]),
        vec![
            ok(json!([])),
            ok(json!({"rows": [], "total": 0})),
            ok(json!({"code": -1})),
        ],
    )
    .await;
    let z = Zone::new("3", "example.com");
    let r = Record {
        id: "rec".into(),
        ..Default::default()
    };
    for expected in [BAD_REPLY, BAD_REPLY, REJECTED] {
        let result = dnsmgr::DnsMgr
            .apply(&c, &z, &Listing::default(), Change::Delete(&r))
            .await;
        assert_eq!(result.unwrap_err(), expected);
    }
    assert_eq!(f.requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn goedge_checks_empty_clusters_before_replacing_zones() {
    let (c, f) = fixture(
        credentials(&[
            ("endpoint", "https://node.invalid/prefix"),
            ("ns_cluster_id", "12"),
        ]),
        vec![
            ok(json!({"code": 200, "data": {"token": "token"}})),
            ok(json!({"code": 200, "data": {}})),
            ok(json!({"code": 200, "data": {"nsCluster": {"id": "13"}}})),
            ok(json!({"code": 200, "data": {"count": 0}})),
            ok(json!({"code": 200, "data": {"nsCluster": {"id": 12}}})),
        ],
    )
    .await;
    assert_eq!(goedge::GoEdge.zones(&c).await.unwrap_err(), BAD_REPLY);
    assert!(goedge::GoEdge.zones(&c).await.unwrap().is_empty());
    let sent = f.requests.lock().unwrap();
    assert_eq!(sent[2].uri, "/prefix/NSClusterService/findNSCluster");
    assert_eq!(body(&sent[2]), json!({"nsClusterId": 12}));
}

#[tokio::test]
async fn dynv6_keeps_null_mx_and_unavailable_service_targets() {
    let p = dynv6::Dynv6;
    let (c, f) = fixture(credentials(&[("token","v6")]),vec![
        ok(json!([
            {"zoneID":30,"id":4,"type":"MX","name":"example.org.","data":".","priority":0},
            {"zoneID":30,"id":5,"type":"SRV","name":"_http._tcp","data":".","priority":0,"port":0,"weight":0}
        ])),
        ok(json!({"id":6})),
        ok(json!({"id":7}))
    ]).await;
    let z = Zone::new("30", "example.org");
    let listing = p.records(&c, &z).await.unwrap();
    assert_eq!(listing.records[0].value, ".");
    assert_eq!(listing.records[1].value, "0 0 0 .");
    for r in &listing.records {
        p.apply(&c, &z, &listing, Change::Create(r)).await.unwrap();
    }
    let req = f.requests.lock().unwrap();
    assert_eq!(body(&req[1])["data"], ".");
    assert_eq!(body(&req[2])["data"], ".");
}

#[tokio::test]
async fn namesilo_only_writes_representable_srv_values_without_an_mx_distance() {
    let p = namesilo::NameSilo;
    let (c,f) = fixture(credentials(&[("api_key","secret")]),vec![
        ok(json!({"reply":{"code":300,"resource_record":[
            {"record_id":"1","type":"SRV","host":"_x._tcp.example.com","ttl":600,"distance":"3","value":"4:443:host.example.com"}
        ]}})),
        ok(json!({"reply":{"code":300,"record_id":"2"}}))
    ]).await;
    let z = Zone::new("example.com", "example.com");
    let listing = p.records(&c, &z).await.unwrap();
    let row = &listing.records[0];
    assert!(row.readonly);
    assert!(
        p.apply(&c, &z, &listing, Change::Create(row))
            .await
            .is_err()
    );
    let new = Record {
        value: "0 4 443 host.example.com".into(),
        readonly: false,
        ..row.clone()
    };
    p.apply(&c, &z, &listing, Change::Create(&new))
        .await
        .unwrap();
    let sent = f.requests.lock().unwrap();
    let params = query(&sent[1]);
    assert_eq!(params["rrvalue"], "4:443:host.example.com");
    assert!(!params.contains_key("rrdistance"));
}

fn panel(kind: &str) -> (u16, String) {
    ok(
        json!({"code":0,"data":{"id":3,"name":"EXAMPLE.com.","aid":12,
        "recordLine":[{"id":"0","name":"默认"}],"minTTL":"60",
        "config":{"type":kind,"status":true,"remark":2,"weight":true}}}),
    )
}

#[tokio::test]
async fn dnsmgr_checks_remote_identity_before_loading_records() {
    for (id, name) in [(4, "example.com"), (3, "different.test")] {
        let (c, f) = fixture(credentials(&[("endpoint","https://panel.test")]), vec![
            ok(json!({"code":0,"data":{"id":id, "name":name,"recordLine":[],"config":{"type":"aws"}}}))
        ]).await;
        let z = Zone::new("3", "example.com");
        assert_eq!(dnsmgr::DnsMgr.records(&c, &z).await.unwrap_err(), BAD_REPLY);
        assert_eq!(f.requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn dnsmgr_paginates_bare_he_arrays_and_goedge_page_local_counts() {
    let r = |id| {
        json!({"RecordId":id,"Name":format!("www-{id}"),"Type":"A","Value":"192.0.2.1",
        "Line":"0","TTL":300,"Status":"1"})
    };
    let first: Vec<_> = (1..=PAGE_SIZE).map(r).collect();
    for key in ["henet", "goedge"] {
        let page = |items: &[Value]| {
            if key == "henet" {
                ok(json!(items))
            } else {
                ok(json!({"total":items.len(),"rows":items}))
            }
        };
        let (c, f) = fixture(
            credentials(&[("endpoint", "https://panel.test")]),
            vec![
                panel(key),
                page(&first),
                page(&[r(101)]),
                panel(key),
                page(&first),
                page(&first),
            ],
        )
        .await;
        let z = Zone::new("3", "example.com");
        let list = dnsmgr::DnsMgr.records(&c, &z).await.unwrap();
        assert_eq!(list.records.len(), 101);
        assert_eq!(list.records.last().unwrap().id, "101");
        assert_eq!(form(&f.requests.lock().unwrap()[2])["offset"], "100");
        assert_eq!(dnsmgr::DnsMgr.records(&c, &z).await.unwrap_err(), BAD_REPLY);
    }
}

#[tokio::test]
async fn dnsmgr_expands_qingcloud_hosts_and_only_uses_value_ids_for_deletion() {
    let host = ok(
        json!({"total":1,"rows":[{"RecordId":"www.example.com","Type":null,"Name":"www",
        "TTL":null,"Value":null,"Status":"0","Count":1}]}),
    );
    let (c, f) = fixture(
        credentials(&[("endpoint", "https://panel.test")]),
        vec![
            panel("qingcloud"),
            host.clone(),
            ok(json!({"total":1,"rows":[
                {"RecordId":"42_6","Type":"A","Value":"192.0.2.1","Name":"www","TTL":300,
                    "Mode":3,"Weight":9,"Status":"1","Line":"0"}
            ]})),
            ok(json!({"code":0})),
            ok(json!({"code":0})),
            panel("qingcloud"),
            host.clone(),
            host,
        ],
    )
    .await;
    let z = Zone::new("3", "example.com");
    let p = dnsmgr::DnsMgr;
    let list = p.records(&c, &z).await.unwrap();
    let r = &list.records[0];
    assert_eq!(p.capabilities(&list).scope, "rrset");
    assert_eq!(r.id, "42_6");
    assert_eq!(r.weight, Some(9));
    let after = Record {
        value: "192.0.2.2".into(),
        ..r.clone()
    };
    p.apply(&c, &z, &list, update(r, &after)).await.unwrap();
    p.apply(&c, &z, &list, Change::Delete(r)).await.unwrap();
    assert_eq!(p.records(&c, &z).await.unwrap_err(), BAD_REPLY);
    let sent = f.requests.lock().unwrap();
    assert_eq!(form(&sent[2])["subdomain"], "www.example.com");
    assert_eq!(form(&sent[3])["mode"], "3");
    assert_eq!(form(&sent[4])["recordid"], "42_6");
}

#[tokio::test]
async fn dnsmgr_treats_multivalue_and_opaque_data_as_read_only() {
    let (c, _f) = fixture(
        credentials(&[("endpoint", "https://panel.test")]),
        vec![
            panel("huawei"),
            ok(
                json!({"total":1,"rows":[{"RecordId":"s","Type":"MX","Name":"@",
            "Value":["10 one.test.","20 two.test."],"TTL":300,"Status":"1","MX":null}]}),
            ),
            panel("technitium"),
            ok(
                json!([{"RecordId":0,"Type":"SOA","Value":"","Name":"@","TTL":300,"Status":1},
            {"RecordId":1,"Type":"APP","Value":"private","Name":"guard","TTL":60,"Status":1}]),
            ),
            panel("dynadot"),
            ok(json!([])),
        ],
    )
    .await;
    let z = Zone::new("3", "example.com");
    let p = dnsmgr::DnsMgr;
    let list = p.records(&c, &z).await.unwrap();
    assert_eq!(p.capabilities(&list).scope, "rrset");
    assert!(list.records[0].readonly);
    assert!(list.records[0].value.contains("20 two.test."));
    let list = p.records(&c, &z).await.unwrap();
    assert!(
        list.records
            .iter()
            .all(|r| r.readonly && !r.value.contains("private"))
    );
    let list = p.records(&c, &z).await.unwrap();
    assert_eq!(p.capabilities(&list).scope, "zone");
    assert!(p.capabilities(&list).types.is_empty());
}
