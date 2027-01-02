use super::*;
use crate::dns::transport::test::{Capture, Fixture, fixture};

fn fields() -> Credentials {
    [
        ("access_key_id", "YourAccessKeyId"),
        ("access_key_secret", "YourAccessKeySecret"),
        ("secret_id", "YourSecretId"),
        ("secret_key", "YourSecretKey"),
        ("region", "ap-southeast-1"),
        ("site_type", "intl"),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect()
}

async fn server(replies: Vec<Value>) -> (Client, Fixture) {
    fixture(
        fields(),
        replies
            .into_iter()
            .map(|v| {
                (
                    200,
                    if v.is_null() {
                        String::new()
                    } else {
                        v.to_string()
                    },
                )
            })
            .collect(),
    )
    .await
}

fn json_body(r: &Capture) -> Value {
    serde_json::from_str(&r.body).unwrap()
}

fn query(r: &Capture, key: &str) -> String {
    url::Url::parse(&format!("https://example.com{}", r.uri))
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == key)
        .unwrap()
        .1
        .into_owned()
}

// Exercise all writes using the first editable row, including a standalone
// status update. These are protocol fixtures, not shared state across requests.
async fn exercise(p: &dyn Provider, replies: Vec<Value>) -> (Listing, Vec<Capture>) {
    let n = replies.len();
    let (c, server) = server(replies).await;
    let zones = p.zones(&c).await.unwrap();
    assert_eq!(zones.len(), 1);
    let z = &zones[0];
    assert_eq!(z.name, "example.com");
    let list = p.records(&c, z).await.unwrap();
    let before = &list.records[0];
    assert!(!before.readonly && before.enabled);
    let new = Record {
        name: "new".into(),
        id: String::new(),
        remark: String::new(),
        weight: None,
        meta: Value::Null,
        ..before.clone()
    };
    p.apply(&c, z, &list, Change::Create(&new)).await.unwrap();
    let mut after = before.clone();
    if before.ttl == 0 {
        after.value = "192.0.2.9".into()
    } else {
        after.ttl += 30
    }
    p.apply(
        &c,
        z,
        &list,
        Change::Update {
            before,
            after: &after,
        },
    )
    .await
    .unwrap();
    if p.spec().status {
        let off = Record {
            enabled: false,
            ..before.clone()
        };
        p.apply(
            &c,
            z,
            &list,
            Change::Update {
                before,
                after: &off,
            },
        )
        .await
        .unwrap();
    }
    p.apply(&c, z, &list, Change::Delete(before)).await.unwrap();
    let requests = std::mem::take(&mut *server.requests.lock().unwrap());
    assert_eq!(requests.len(), n);
    for req in &requests {
        let auth = req.headers["authorization"].to_str().unwrap();
        assert!(!auth.is_empty());
        for secret in ["YourAccessKeySecret", "YourSecretKey"] {
            assert!(
                !auth.contains(secret) && !req.uri.contains(secret) && !req.body.contains(secret)
            );
        }
    }
    (list, requests)
}

#[test]
fn signers_match_fixed_examples() {
    let c = Client::new(fields(), false);
    // Alibaba Cloud's public ACS3 worked example.
    // https://help.aliyun.com/zh/sdk/product-overview/v3-request-structure-and-signature
    let mut req = Request::new(
        "POST",
        "ecs.cn-shanghai.aliyuncs.com",
        "/",
        &json!({
            "RegionId":"cn-shanghai","ImageId":"win2019_1809_x64_dtc_zh-cn_40G_alibase_20230811.vhd"
        }),
    );
    req.header("x-acs-action", "RunInstances");
    req.header("x-acs-version", "2014-05-26");
    req.header("x-acs-date", "2023-10-26T10:22:32Z");
    req.header("x-acs-signature-nonce", "3156853299f313e23d1673dc12e1703d");
    req.header("x-acs-content-sha256", req.body_hash());
    assert!(
        req.acs3(&c).ends_with(
            "Signature=06563a9e1b43f5dfe96b81484da74bceab24a1d853912eee15083a6f0f3283c0"
        )
    );

    // Fixed dummy inputs cross-checked with a separate HMAC implementation.
    let mut req = Request::new(
        "PUT",
        "dns.baidubce.com",
        "/v1/dns/zone/example.com/record/12",
        &json!({"disable":"","clientToken":"a+b"}),
    );
    let time = "2024-06-01T12:34:56Z";
    req.header("x-bce-date", time);
    assert!(req.bce(&c, time).ends_with(
        "/host;x-bce-date/c3390ed55d04c2971bb80608e86dc8a38b40271645fff4bbb7e14e0c77d64ae5"
    ));

    let mut req = Request::new("POST", "teo.tencentcloudapi.com", "/", &Value::Null);
    req.json(&json!({"Limit":100}));
    req.header("content-type", "application/json; charset=utf-8");
    req.header("x-tc-action", "describezones");
    let auth = req.scoped(
        "TC3-HMAC-SHA256",
        "YourAccessKeyId",
        "TC3YourAccessKeySecret",
        "1717200000",
        "2024-06-01/teo/tc3_request",
    );
    assert!(
        auth.ends_with(
            "Signature=d96a9fb3e3e47f3394549bbff5122ee9fc8fb97e9799704af954f2da681f41a8"
        )
    );
}

fn ali(mut response: Value) -> Value {
    response["RequestId"] = json!("request");
    response
}

#[tokio::test]
async fn aliyun_signs_encoded_rpc_and_uses_distinct_status_api() {
    let (list,req)=exercise(&alibaba::Aliyun, vec![
        ali(json!({"TotalCount":1,"Domains":{"Domain":[{"DomainId":"d","DomainName":"EXAMPLE.com.","RecordCount":1}]}})),
        ali(json!({"TotalCount":1,"DomainRecords":{"Record":[{"RecordId":"r","RR":"WWW","Type":"TXT",
            "Line":"telecom","TTL":600,"Status":"ENABLE","Value":"foo +&%/中文","Remark":"test"}]}})),
        ali(json!({"MinTtl":60,"RecordLines":{"RecordLine":[{"LineCode":"telecom","LineDisplayName":"电信"}]}})),
        ali(json!({"RecordId":"added"})),ali(json!({"RecordId":"r"})),ali(json!({"Status":"Disable","RecordId":"r"})),ali(json!({"RecordId":"r"}))
    ]).await;
    assert_eq!(list.lines[1], Line::new("telecom", "电信"));
    assert_eq!(list.min_ttl, Some(60));
    assert_eq!(list.records[0].name, "www");
    assert_eq!(req[0].headers["host"], "alidns.aliyuncs.com");
    assert!(
        req[0].headers["authorization"]
            .to_str()
            .unwrap()
            .starts_with("ACS3-HMAC-SHA256 Credential=YourAccessKeyId,")
    );
    assert_eq!(req[3].headers["x-acs-action"], "AddDomainRecord");
    assert!(
        req[3]
            .uri
            .contains("Value=foo%20%2B%26%25%2F%E4%B8%AD%E6%96%87")
    );
    assert!(!req[3].uri.contains("Priority"));
    assert_eq!(req[4].headers["x-acs-action"], "UpdateDomainRecord");
    assert_eq!(query(&req[4], "RecordId"), "r");
    assert_eq!(req[5].headers["x-acs-action"], "SetDomainRecordStatus");
    assert_eq!(query(&req[5], "Status"), "Disable");
    assert_eq!(req[6].headers["x-acs-action"], "DeleteDomainRecord");
}

#[tokio::test]
async fn aliyun_reports_partial_writes_without_replaying_them() {
    let (c, s) = server(vec![
        ali(json!({"RecordId":"r"})),
        json!({"Code":"Forbidden"}),
    ])
    .await;
    let z = Zone::new("d", "example.com");
    let before = Record {
        id: "r".into(),
        value: "192.0.2.1".into(),
        weight: Some(10),
        ..Default::default()
    };
    let after = Record {
        weight: Some(20),
        remark: "maintenance".into(),
        ..before.clone()
    };
    let result = alibaba::Aliyun
        .apply(
            &c,
            &z,
            &Listing::default(),
            Change::Update {
                before: &before,
                after: &after,
            },
        )
        .await;
    assert!(matches!(result, Err(DnsError::Unknown(_))));
    let req = s.requests.lock().unwrap();
    assert_eq!(req.len(), 2);
    assert_eq!(req[0].headers["x-acs-action"], "UpdateDNSSLBWeight");
    assert_eq!(query(&req[0], "Weight"), "20");
    assert_eq!(req[1].headers["x-acs-action"], "UpdateDomainRecordRemark");
}

#[tokio::test]
async fn esa_preserves_proxy_origin_auto_ttl_and_compound_records() {
    let (list,req)=exercise(&alibaba::Esa,vec![
        ali(json!({"TotalCount":1,"Sites":[{"SiteId":31,"SiteName":"example.com"}]})),
        ali(json!({"TotalCount":4,"Records":[
            {"RecordId":1,"RecordName":"example.com","RecordType":"A/AAAA","Data":{"Value":"192.0.2.1"},"Ttl":1,"Comment":"active","Proxied":true,"BizName":"api","HttpPorts":"80,8080","HttpsPorts":"443"},
            {"RecordId":2,"RecordName":"www.example.com.","RecordType":"A/AAAA","Data":{"Value":"192.0.2.1,192.0.2.2"},"Ttl":1},
            {"RecordId":3,"RecordName":"example.com","RecordType":"CAA","Data":{"Flag":0,"Tag":"issue","Value":"ca.example"},"Ttl":30},
            {"RecordId":4,"RecordName":"_xmpp._tcp.example.com","RecordType":"SRV","Data":{"Priority":0,"Weight":1,"Port":5222,"Value":"jabber.example"},"Ttl":30}
        ]})),
        ali(json!({"RecordId":5})),ali(json!({})),ali(json!({}))
    ]).await;
    let r = &list.records[0];
    assert_eq!(
        (r.name.as_str(), r.kind.as_str(), r.ttl, r.proxied),
        ("@", "A", 0, true)
    );
    assert!(list.records[1].readonly);
    assert_eq!(list.records[2].value, "0 issue \"ca.example\"");
    assert_eq!(list.records[3].value, "0 1 5222 jabber.example");
    assert_eq!(req[0].headers["host"], "esa.ap-southeast-1.aliyuncs.com");
    assert_eq!(query(&req[0], "AccessType"), "NS");
    assert_eq!(req[1].method, "GET");
    assert_eq!(req[2].method, "POST");
    assert_eq!(query(&req[2], "RecordName"), "new.example.com");
    assert_eq!(query(&req[2], "Type"), "A/AAAA");
    assert_eq!(query(&req[3], "Ttl"), "1");
    assert_eq!(query(&req[3], "BizName"), "api");
    assert_eq!(query(&req[3], "HttpPorts"), "80,8080");
    assert_eq!(query(&req[3], "HttpsPorts"), "443");
    assert_eq!(query(&req[3], "Proxied"), "true");
    assert_eq!(query(&req[3], "Data"), r#"{"Value":"192.0.2.9"}"#);
    assert_eq!(req[4].headers["x-acs-action"], "DeleteRecord");
    assert_eq!(query(&req[4], "RecordId"), "1");
}

fn tc(response: Value) -> Value {
    json!({"Response":ali(response)})
}

#[tokio::test]
async fn dnspod_paginates_offsets_and_preserves_line_weight_and_note() {
    let (list,req)=exercise(&tencent::DnsPod,vec![
        tc(json!({"DomainCountInfo":{"DomainTotal":1},"DomainList":[{"DomainId":301,"Name":"example.com"}]})),
        tc(json!({"RecordCountInfo":{"TotalCount":2},"RecordList":[{"RecordId":891,"Name":"foo","Line":"电信","LineId":"10=1","Status":"ENABLE","Value":"192.0.2.1","TTL":300,"Type":"A","Weight":55,"Remark":"test"}]})),
        tc(json!({"RecordCountInfo":{"TotalCount":2},"RecordList":[{"RecordId":892,"Name":"@","LineId":"0","Status":"ENABLE","Value":"ns1.example.","TTL":600,"Type":"NS","DefaultNS":true}]})),
        tc(json!({"LineList":[{"Useful":false,"SubGroup":[{"LineId":"10=1","LineName":"电信","Useful":true}]}]})),
        tc(json!({"PurviewList":[{"Name":"记录 TTL 最低","Value":"30"}]})),
        tc(json!({"RecordId":893})),tc(json!({"RecordId":891})),tc(json!({"RecordId":891})),tc(json!({"RecordId":891}))
    ]).await;
    assert!(list.records[1].readonly);
    assert_eq!(list.min_ttl, Some(30));
    assert_eq!(list.lines[1], Line::new("10=1", "电信"));
    assert_eq!(req[0].headers["host"], "dnspod.tencentcloudapi.com");
    assert!(
        req[0].headers["authorization"]
            .to_str()
            .unwrap()
            .contains("/dnspod/tc3_request, SignedHeaders=content-type;host;x-tc-action")
    );
    assert_eq!(json_body(&req[2])["Offset"], 1);
    assert_eq!(req[5].headers["x-tc-action"], "CreateRecord");
    assert_eq!(req[6].headers["x-tc-action"], "ModifyRecord");
    let body = json_body(&req[6]);
    assert_eq!(body["DomainId"], 301);
    assert_eq!(body["RecordId"], 891);
    assert_eq!(body["RecordLine"], "电信");
    assert_eq!(body["RecordLineId"], "10=1");
    assert_eq!(body["Remark"], "test");
    assert_eq!(body["Weight"], 55);
    assert_eq!(req[7].headers["x-tc-action"], "ModifyRecordStatus");
    assert_eq!(json_body(&req[7])["Status"], "DISABLE");
    assert_eq!(req[8].headers["x-tc-action"], "DeleteRecord");
}

#[tokio::test]
async fn edgeone_uses_modify_dns_records_even_for_one_change() {
    let (list,req)=exercise(&tencent::EdgeOne,vec![
        tc(json!({"TotalCount":1,"Zones":[{"ZoneId":"z1","ZoneName":"example.com"}]})),
        tc(json!({"TotalCount":1,"DnsRecords":[{"RecordId":"r1","Name":"WWW.example.com","Type":"A","Content":"192.0.2.1","Location":"Default","TTL":300,"Status":"enable","Weight":0}]})),
        tc(json!({"RecordId":"r2"})),tc(json!({})),tc(json!({})),tc(json!({}))
    ]).await;
    assert_eq!(list.records[0].weight, Some(0));
    assert_eq!(req[0].headers["host"], "teo.intl.tencentcloudapi.com");
    assert_eq!(json_body(&req[0])["Filters"][0]["Values"][0], "full");
    assert_eq!(req[2].headers["x-tc-action"], "CreateDnsRecord");
    assert_eq!(json_body(&req[2])["Weight"], -1);
    assert_eq!(req[3].headers["x-tc-action"], "ModifyDnsRecords");
    assert_eq!(
        json_body(&req[3]),
        json!({"ZoneId":"z1","DnsRecords":[{
            "RecordId":"r1","Name":"www.example.com","Type":"A","Location":"Default","TTL":330,"Content":"192.0.2.1","Weight":0
        }]})
    );
    assert_eq!(req[4].headers["x-tc-action"], "ModifyDnsRecordsStatus");
    assert_eq!(
        json_body(&req[4]),
        json!({"ZoneId":"z1","RecordsToDisable":["r1"]})
    );
    assert_eq!(req[5].headers["x-tc-action"], "DeleteDnsRecords");
    assert_eq!(json_body(&req[5])["RecordIds"], json!(["r1"]));
}
#[tokio::test]
async fn baidu_escapes_next_marker_and_uses_native_empty_success_response() {
    let (list,req)=exercise(&baidu::Baidu,vec![
        json!({"isTruncated":false,"zones":[{"id":"z","name":"example.com"}]}),
        json!({"isTruncated":true,"nextMarker":"1+/=","records":[{"id":"r","type":"MX","rr":"@","priority":10,"value":"mx.example.com.","status":"enable","line":"ct","ttl":300,"description":"mail"}]}),
        json!({"isTruncated":false,"records":[{"id":"s","type":"A","rr":"web","value":"192.0.2.1","status":"failed","line":"default","ttl":600}]}),
        Value::Null,Value::Null,Value::Null,Value::Null
    ]).await;
    assert_eq!(list.records[0].priority, Some(10));
    assert!(list.records[1].readonly);
    assert_eq!(req[0].headers["host"], "dns.baidubce.com");
    assert!(
        req[0].headers["authorization"]
            .to_str()
            .unwrap()
            .starts_with("bce-auth-v1/YourAccessKeyId/")
    );
    assert!(req[2].uri.contains("marker=1%2B%2F%3D"));
    assert_eq!(req[3].method, "POST");
    assert_eq!(json_body(&req[3])["line"], "ct");
    assert_eq!(req[4].method, "PUT");
    assert_eq!(
        json_body(&req[4]),
        json!({"rr":"@","type":"MX","value":"mx.example.com.","ttl":330,"priority":10,"description":"mail"})
    );
    assert!(
        req[5]
            .uri
            .starts_with("/v1/dns/zone/example.com/record/r?clientToken=")
    );
    assert!(req[5].uri.ends_with("&disable="));
    assert!(req[5].body.is_empty());
    assert_eq!(req[6].method, "DELETE");
}

fn jd(result: Value) -> Value {
    json!({"requestId":"request","result":result})
}

#[tokio::test]
async fn jdcloud_uses_terminal_view_id_and_roundtrips_srv_fields() {
    let (list,req)=exercise(&jdcloud::JdCloud,vec![
        jd(json!({"totalCount":1,"dataList":[{"id":150,"domainName":"example.com"}]})),
        jd(json!({"totalCount":2,"dataList":[
            {"id":10,"hostRecord":"_http._tcp","type":"SRV","hostValue":"srv.example.com.","ttl":300,"viewValue":[9,101],"mxPriority":1,"weight":25,"port":443,"resolvingStatus":"2"},
            {"id":11,"hostRecord":"web","type":"A","hostValue":"192.0.2.1","ttl":600,"viewValue":[-1],"resolvingStatus":2,"jcloudRes":true}
        ]})),
        jd(json!({"dataList":[{"id":150,"packId":3}]})),
        jd(json!({"data":[{"viewName":"","children":[{"value":101,"label":"电信","disabled":false}]}]})),
        jd(json!({"dataList":{"id":12}})),jd(json!({})),jd(json!({})),jd(json!({}))
    ]).await;
    assert_eq!(list.lines[1], Line::new("101", "电信"));
    assert_eq!(list.records[0].weight, None);
    assert_eq!(list.records[0].value, "1 25 443 srv.example.com.");
    assert!(list.records[1].readonly);
    assert_eq!(req[0].headers["host"], "domainservice.jdcloud-api.com");
    assert!(
        req[0].headers["authorization"]
            .to_str()
            .unwrap()
            .contains("/cn-north-1/domainservice/jdcloud2_request")
    );
    assert_eq!(req[4].method, "POST");
    assert_eq!(req[5].method, "PUT");
    assert_eq!(
        req[5].uri,
        "/v2/regions/cn-north-1/domain/150/ResourceRecord/10"
    );
    assert_eq!(
        json_body(&req[5]),
        json!({"req":{
            "domainName":"example.com","hostRecord":"_http._tcp","type":"SRV","hostValue":"srv.example.com.",
            "ttl":330,"mxPriority":1,"weight":25,"port":443,"viewValue":101
        }})
    );
    assert!(req[6].uri.ends_with("/10/status"));
    assert_eq!(json_body(&req[6]), json!({"action":"disable"}));
    assert_eq!(req[7].method, "DELETE");
    assert_eq!(req[7].uri, req[5].uri);
}

fn volc(result: Value) -> Value {
    json!({"ResponseMetadata":{"RequestId":"request"},"Result":result})
}

#[tokio::test]
async fn volcengine_preserves_combined_mx_value_and_reads_custom_lines() {
    let (list,req)=exercise(&volcengine::Volcengine,vec![
        volc(json!({"Total":1,"Zones":[{"ZID":200,"ZoneName":"example.com"}]})),
        volc(json!({"TotalCount":1,"Records":[{"RecordID":"mx-id","Host":"@","Type":"MX","Value":"10 mx.example.com.","Enable":true,"Line":"abc","TTL":3600,"Remark":"mail"}]})),
        volc(json!({"TradeCode":"professional_inner"})),
        volc(json!({"TotalCount":1,"Lines":[{"Value":"ct","Name":"电信"}]})),
        volc(json!({"TotalCount":1,"CustomerLines":[{"Line":"abc","NameCN":"专用"}]})),
        volc(json!({"RecordID":"new"})),volc(json!({"RecordID":"mx-id"})),volc(json!({"RecordID":"mx-id","Enable":false})),volc(json!({}))
    ]).await;
    assert_eq!(list.min_ttl, Some(300));
    assert_eq!(list.lines[2], Line::new("abc", "专用"));
    assert_eq!(list.records[0].priority, Some(10));
    assert_eq!(list.records[0].value, "mx.example.com.");
    assert_eq!(req[0].headers["host"], "dns.volcengineapi.com");
    assert!(
        req[0].headers["authorization"]
            .to_str()
            .unwrap()
            .contains("/cn-north-1/DNS/request")
    );
    assert_eq!(query(&req[5], "Action"), "CreateRecord");
    assert_eq!(json_body(&req[5])["ZID"], 200);
    assert_eq!(query(&req[6], "Action"), "UpdateRecord");
    assert_eq!(json_body(&req[6])["RecordID"], "mx-id");
    assert_eq!(json_body(&req[6])["Value"], "10 mx.example.com.");
    assert_eq!(req[6].headers["x-content-sha256"], sha256(&req[6].body));
    assert_eq!(query(&req[7], "Action"), "UpdateRecordStatus");
    assert_eq!(
        json_body(&req[7]),
        json!({"RecordID":"mx-id","Enable":false})
    );
    assert_eq!(query(&req[8], "Action"), "DeleteRecord");
}

#[tokio::test]
async fn cloud_apis_reject_success_status_with_embedded_errors_and_bad_responses() {
    let mut adapters = Vec::new();
    register(&mut adapters);
    for p in adapters {
        let code = "AuthFailure";
        let error = match p.spec().key {
            "aliyun" | "aliyunesa" => json!({"Code":code}),
            "dnspod" | "tencenteo" => tc(json!({"Error":{"Code":code}})),
            "baidu" => json!({"code":code}),
            "jdcloud" => json!({"error":{"status":code}}),
            "huoshan" => json!({"ResponseMetadata":{"Error":{"Code":code}}}),
            _ => unreachable!(),
        };
        let (c, _s) = server(vec![
            error,
            json!({"provider_details":"YourAccessKeySecret"}),
        ])
        .await;
        let z = Zone::new("12", "example.com");
        let r = Record {
            id: "23".into(),
            ..Default::default()
        };
        let list = Listing::default();
        assert_eq!(
            p.apply(&c, &z, &list, Change::Delete(&r)).await,
            Err(DnsError::Auth)
        );
        assert_eq!(
            p.apply(&c, &z, &list, Change::Delete(&r)).await,
            Err(BAD_REPLY)
        );
    }
}

#[tokio::test]
async fn incomplete_repeated_and_oversize_cloud_pages_fail_closed() {
    let page = ali(
        json!({"TotalCount":2,"Domains":{"Domain":[{"DomainId":"d","DomainName":"example.com"}]}}),
    );
    let (c, _s) = server(vec![
        page.clone(),
        page,
        ali(json!({"TotalCount":1})),
        ali(json!({"TotalCount":MAX_ITEMS+1})),
    ])
    .await;
    assert_eq!(alibaba::Aliyun.zones(&c).await, Err(BAD_REPLY));
    assert_eq!(alibaba::Aliyun.zones(&c).await, Err(BAD_REPLY));
    assert_eq!(alibaba::Aliyun.zones(&c).await, Err(TOO_MANY));
    let cursor = json!({"isTruncated":true,"nextMarker":"repeat","zones":[]});
    let (c, _s) = server(vec![cursor.clone(), cursor]).await;
    assert_eq!(baidu::Baidu.zones(&c).await, Err(BAD_REPLY));
}
