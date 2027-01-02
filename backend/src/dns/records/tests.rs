use super::*;
use serde_json::json;

fn rr(id: &str, kind: &str, value: &str) -> Record {
    Record {
        id: id.into(),
        name: "www".into(),
        kind: kind.into(),
        value: value.into(),
        ..Record::default()
    }
}

fn list(records: Vec<Record>) -> Listing {
    Listing {
        records,
        ..Default::default()
    }
}

fn spec(key: &str) -> Spec {
    provider(key).unwrap().spec()
}

fn zone() -> Zone {
    Zone::new("zone", "example.com")
}

fn create(key: &str, target: Record) -> Result<Record> {
    let mut edits = plan(
        &spec(key),
        &zone(),
        &Listing::default(),
        &[Operation::Create { record: target }],
    )?;
    Ok(edits.pop().unwrap().after.unwrap())
}

fn update(key: &str, current: &Listing, target: Record) -> Result<Edit> {
    let mut edits = plan(
        &spec(key),
        &zone(),
        current,
        &[Operation::Update { record: target }],
    )?;
    Ok(edits.remove(0))
}

#[test]
fn change_payload_is_tagged_and_rejects_untrusted_metadata() {
    let mut data = json!({"version":"v","changes":[
        {"action":"create","record":rr("","A","192.0.2.1")},
        {"action":"update","record":rr("old","A","192.0.2.2")},
        {"action":"delete","id":"other"}
    ]});
    assert_eq!(
        serde_json::from_value::<Mutation>(data.clone())
            .unwrap()
            .changes
            .len(),
        3
    );
    data["changes"][0]["record"]["meta"] = json!({"server":"forged"});
    assert!(serde_json::from_value::<Mutation>(data).is_err());
    for invalid in [
        json!({"action":"delete","id":"1","force":true}),
        json!({"action":"pause","id":"1"}),
    ] {
        assert!(serde_json::from_value::<Operation>(invalid).is_err());
    }
    let mut fake = rr("", "A", "192.0.2.3");
    fake.meta = json!({"id":"fake"});
    assert!(create("aws", fake).unwrap().meta.is_null());
}

#[test]
fn prepare_refuses_malformed_identity_and_keeps_unsupported_wire_values() {
    let a = rr("a", "A", "192.0.2.1");
    for id in ["", " ", "\n", "a"] {
        let mut rows = list(vec![a.clone(), rr(id, "TXT", "x")]);
        assert_eq!(prepare(&spec("aws"), &mut rows), Err(BAD_REPLY));
    }
    let mut mx = rr("mx", "mx", "MaIl.EXAMPLE.com.");
    mx.name = "FoO".into();
    mx.priority = Some(0);
    mx.meta = json!({"raw":"0 MaIl.EXAMPLE.com."});
    let mut rows = list(vec![
        mx,
        rr("a", "HTTPS", "1 . alpn=h2"),
        rr("b", "TXT", &"x".repeat(8193)),
        Record {
            ttl: 0,
            ..rr("zero", "A", "192.0.2.1")
        },
        Record {
            name: "@".into(),
            ..rr("ns", "NS", "ns.example.")
        },
    ]);
    prepare(&spec("aws"), &mut rows).unwrap();
    let row = &rows.records[0];
    assert_eq!(
        (&*row.name, &*row.kind, &*row.value),
        ("foo", "MX", "MaIl.EXAMPLE.com.")
    );
    assert_eq!(row.meta["raw"], "0 MaIl.EXAMPLE.com.");
    assert!(!row.readonly);
    assert!(rows.records[1..].iter().all(|r| r.readonly));
    assert_eq!(rows.records[2].value.len(), 8193);
    assert_eq!(rows.records[3].ttl, 0);
    let mut forged = rows.records[1].clone();
    forged.readonly = false;
    forged.kind = "TXT".into();
    assert!(update("aws", &rows, forged).is_err());
    assert!(
        plan(
            &spec("aws"),
            &zone(),
            &rows,
            &[Operation::Delete { id: "ns".into() }]
        )
        .is_err()
    );
}

#[test]
fn owner_uses_idna_label_and_zone_length_limits() {
    let mut row = rr("", "A", "192.0.2.1");
    for (raw, expected) in [
        ("@", "@"),
        ("*.Shop", "*.shop"),
        ("_Acme-Challenge", "_acme-challenge"),
        ("例子", "xn--fsqu00a"),
    ] {
        row.name = raw.into();
        assert_eq!(create("aws", row.clone()).unwrap().name, expected);
    }
    for bad in [
        "", ".", "..", "www.", "a..b", "x.*", "*foo", "-a", "a-", "a/b", "x b", "x@y",
    ] {
        row.name = bad.into();
        assert!(create("aws", row.clone()).is_err(), "{bad:?}");
    }
    row.name = "a".repeat(64);
    assert!(create("aws", row.clone()).is_err());
    row.name = vec!["a".repeat(63); 4].join(".");
    assert!(create("aws", row).is_err());
}

#[test]
fn validates_address_family_mx_srv_caa_and_preserves_txt_bytes() {
    for (kind, value) in [
        ("A", "2001:db8::1"),
        ("AAAA", "192.0.2.1"),
        ("A", "999.1.1.1"),
        ("MX", "mail.example."),
        ("CNAME", "WWW.example.COM."),
        ("CNAME", "https://example.com"),
        ("SRV", "1 2 65536 target"),
        ("SRV", "1 2 3 bad target"),
        ("CAA", "256 issue \"issuer\""),
        ("CAA", "0 issue unquoted"),
        ("TXT", "bad\0value"),
    ] {
        assert!(create("aws", rr("", kind, value)).is_err(), "{kind}");
    }
    let mut mx = rr("", "MX", "MAIL.Example.com.");
    mx.priority = Some(0);
    assert_eq!(create("aws", mx.clone()).unwrap().value, "mail.example.com");
    mx.kind = "TXT".into();
    assert!(create("aws", mx).is_err());
    let mut srv = rr("", "SRV", "00 5 443   ENDPOINT.example.com.");
    srv.name = "_https._tcp".into();
    assert_eq!(
        create("aws", srv).unwrap().value,
        "0 5 443 endpoint.example.com"
    );
    assert_eq!(
        create("aws", rr("", "CAA", "0 issue \"ca.example; account=123\""))
            .unwrap()
            .value,
        "0 issue \"ca.example; account=123\""
    );
    let mut txt = rr("", "TXT", "  \tkeep  \"these spaces\" ");
    assert_eq!(create("aws", txt.clone()).unwrap(), txt);
    txt.remark = "字".repeat(500);
    txt.value = "x".repeat(8192);
    assert!(create("cloudflare", txt.clone()).is_ok());
    txt.remark.push('字');
    assert!(create("cloudflare", txt.clone()).is_err());
    txt.remark.clear();
    txt.value.push('x');
    assert!(create("cloudflare", txt).is_err());
}

#[test]
fn line_catalog_and_dynamic_ttl_apply_while_unlisted_old_lines_survive() {
    let mut r = rr("1", "A", "192.0.2.1");
    r.line = "private".into();
    let mut listing = list(vec![r.clone()]);
    listing.min_ttl = Some(300);
    listing.lines = vec![Line::new("default", "默认"), Line::new("cn", "中国")];
    r.ttl = 299;
    assert!(update("dnspod", &listing, r.clone()).is_err());
    r.ttl = 300;
    assert!(update("dnspod", &listing, r.clone()).is_ok());
    r.line = "missing".into();
    assert!(update("dnspod", &listing, r.clone()).is_err());
    r.line.clear();
    assert_eq!(
        update("dnspod", &listing, r).unwrap().after.unwrap().line,
        "default"
    );
    let mut v = rr("", "A", "192.0.2.1");
    assert!(create("dynv6", v.clone()).is_err());
    v.ttl = 0;
    assert!(create("dynv6", v.clone()).is_ok());
    assert!(create("aws", v).is_err());
}

#[test]
fn cloudflare_proxied_ttl_and_flattened_apex_respect_conflict_rules() {
    let mut alias = rr("", "CNAME", "origin.example.com");
    alias.name = "@".into();
    alias.proxied = true;
    assert_eq!(create("cloudflare", alias.clone()).unwrap().ttl, 0);
    let mut rows = list(vec![
        Record {
            name: "@".into(),
            ..rr("txt", "TXT", "verify")
        },
        Record {
            name: "@".into(),
            priority: Some(10),
            ..rr("mx", "MX", "mail.example.")
        },
        Record {
            name: "@".into(),
            readonly: true,
            ..rr("ns", "NS", "ns.example.")
        },
    ]);
    let ops = [Operation::Create {
        record: alias.clone(),
    }];
    assert!(plan(&spec("cloudflare"), &zone(), &rows, &ops).is_ok());
    rows.records.push(Record {
        name: "@".into(),
        ..rr("a", "A", "192.0.2.2")
    });
    assert!(plan(&spec("cloudflare"), &zone(), &rows, &ops).is_err());
    let mut txt = rr("", "TXT", "some text");
    txt.proxied = true;
    assert!(create("cloudflare", txt).is_err());
    let a = Record {
        meta: json!(false),
        ..rr("1", "A", "192.0.2.1")
    };
    assert!(
        update(
            "cloudflare",
            &list(vec![a.clone()]),
            Record { proxied: true, ..a }
        )
        .is_err()
    );
}

#[test]
fn enables_are_standalone_native_updates_and_cannot_be_faked() {
    let old = rr("1", "A", "192.0.2.1");
    let mut rows = list(vec![old.clone()]);
    let mut off = Record {
        enabled: false,
        ..old.clone()
    };
    assert!(update("dnspod", &rows, off.clone()).is_ok());
    assert!(update("cloudflare", &rows, off.clone()).is_err());
    rows.meta = json!({"status":1,"type":"cloudflare"});
    assert!(update("dnsmgr", &rows, off.clone()).is_err());
    off.value = "192.0.2.2".into();
    assert!(update("dnspod", &rows, off.clone()).is_err());
    off.id.clear();
    assert!(create("dnspod", off).is_err());
    assert!(create("dnspod", old).is_err());
}

#[test]
fn weight_zero_and_provider_specific_options_do_not_cross_protocols() {
    let mut a = rr("", "A", "192.0.2.1");
    a.weight = Some(0);
    assert_eq!(create("dnspod", a.clone()).unwrap().weight, None);
    assert_eq!(create("tencenteo", a.clone()).unwrap().weight, Some(0));
    assert!(create("aws", a.clone()).is_err());
    assert!(create("aliyun", a.clone()).is_err());
    a.weight = None;
    a.remark = "note".into();
    assert!(create("aws", a.clone()).is_err());
    a.id = "one".into();
    let rows = list(vec![a.clone()]);
    a.ttl += 60;
    assert!(update("namesilo", &rows, a.clone()).is_ok());
    a.name = "new".into();
    assert!(update("aliyunesa", &rows, a.clone()).is_err());
    assert!(update("west", &rows, a).is_err());
}

#[test]
fn batch_rejects_duplicate_targets_conflicts_and_unknown_ids_before_dispatch() {
    let a = rr("1", "A", "192.0.2.1");
    let listing = list(vec![a.clone()]);
    let remove = Operation::Delete { id: "1".into() };
    let add = Operation::Create {
        record: rr("", "A", "192.0.2.2"),
    };
    let cname = Operation::Create {
        record: rr("", "CNAME", "origin.example.com"),
    };
    let run = |ops: &[Operation]| plan(&spec("aws"), &zone(), &listing, ops);
    assert!(run(&[]).is_err());
    assert!(run(&vec![remove.clone(); 51]).is_err());
    assert!(run(&[remove.clone(), remove.clone()]).is_err());
    assert!(run(&[remove.clone(), add.clone(), add.clone()]).is_err());
    assert!(run(&[remove.clone(), add, cname.clone()]).is_err());
    assert!(run(&[remove, cname.clone()]).is_ok());
    assert!(run(&[cname]).is_err());
    let err = run(&[Operation::Delete {
        id: "missing".into(),
    }])
    .unwrap_err();
    assert_eq!(err.0, StatusCode::CONFLICT);
    assert!(update("aws", &listing, a).is_err());
    let mut routes = listing;
    routes.lines = vec![Line::new("d", "默认"), Line::new("local", "本地")];
    prepare(&spec("dnspod"), &mut routes).unwrap();
    let different = Operation::Create {
        record: Record {
            line: "local".into(),
            ..rr("", "A", "192.0.2.1")
        },
    };
    assert!(plan(&spec("dnspod"), &zone(), &routes, &[different]).is_ok());
}

#[test]
fn record_sets_and_zone_rewrites_cannot_change_siblings() {
    let a = rr("1", "A", "192.0.2.1");
    let b = rr("2", "A", "192.0.2.2");
    let rows = list(vec![a.clone(), b]);
    for key in ["aws", "powerdns", "huawei", "qingcloud", "dynadot"] {
        assert!(
            update(
                key,
                &rows,
                Record {
                    ttl: 700,
                    ..a.clone()
                }
            )
            .is_err(),
            "{key}"
        );
        assert!(
            update(
                key,
                &rows,
                Record {
                    value: "192.0.2.3".into(),
                    ..a.clone()
                }
            )
            .is_ok(),
            "{key}"
        );
    }
    let off = Record {
        enabled: false,
        ..a.clone()
    };
    assert!(update("huawei", &rows, off.clone()).is_err());
    assert!(update("powerdns", &rows, off).is_ok());
    let mut locked = rows;
    locked.records[1].readonly = true;
    assert!(
        update(
            "aws",
            &locked,
            Record {
                value: "192.0.2.3".into(),
                ..a
            }
        )
        .is_err()
    );
}

#[test]
fn dynadot_can_retain_parsed_forwarders_but_rejects_unknown_zone_attributes() {
    let mut rows = list(vec![
        rr("1", "A", "192.0.2.1"),
        Record {
            readonly: true,
            meta: json!({"extra":"2"}),
            ..rr("2", "FORWARD", "https://example.com/")
        },
        Record {
            readonly: true,
            meta: json!({"extra":"alias"}),
            ..rr("3", "EMAIL", "admin@example.com")
        },
    ]);
    rows.meta = json!({"locked":false,"ttl":600});
    let r = rr("1", "A", "192.0.2.2");
    assert!(update("dynadot", &rows, r.clone()).is_ok());
    rows.meta["locked"] = json!(true);
    assert!(update("dynadot", &rows, r.clone()).is_err());
    rows.meta["locked"] = json!(false);
    rows.records[2].kind = "UNKNOWN".into();
    assert!(update("dynadot", &rows, r).is_err());
}

#[test]
fn remaining_edits_rebind_fresh_metadata_and_fail_on_stale_or_ambiguous_ids() {
    let mut a = rr("1", "A", "192.0.2.1");
    a.meta = json!({"generation":1});
    let mut rows = list(vec![a.clone()]);
    let target = Record {
        value: "192.0.2.3".into(),
        meta: json!({"forged":true}),
        ..a
    };
    let edit = update("aws", &rows, target).unwrap();
    assert_eq!(edit.after.as_ref().unwrap().meta, json!({"generation":1}));
    rows.records[0].meta = json!({"generation":2});
    let Change::Update { before, .. } = for_live(&edit, &rows).unwrap() else {
        panic!()
    };
    assert_eq!(before.meta["generation"], 2);
    let mut lost = rows.clone();
    lost.records[0].id = "changed".into();
    assert_eq!(for_live(&edit, &lost).unwrap_err().0, StatusCode::CONFLICT);
    let mut stale = rows.clone();
    stale.records[0].ttl += 1;
    assert!(for_live(&edit, &stale).is_err());
    rows.records.push(rows.records[0].clone());
    assert!(for_live(&edit, &rows).is_err());
}

#[test]
fn versions_bind_identity_and_ignore_order_and_private_wire_metadata() {
    let empty = Listing::default();
    assert_ne!(
        version(1, 2, 3, "example.com", &empty),
        version(1, 2, 3, "elsewhere.example", &empty)
    );
    let mut current = list(vec![
        rr("a", "AAAA", "2001:db8::1"),
        rr("b", "CNAME", "Origin.Example.com."),
    ]);
    let digest = version(1, 2, 3, "example.com", &current);
    assert_ne!(digest, version(1, 2, 4, "example.com", &current));
    assert_ne!(digest, version(2, 2, 3, "example.com", &current));
    assert_ne!(digest, version(1, 3, 3, "example.com", &current));
    current.records.reverse();
    current.records[0].meta = json!({"timestamp":"new"});
    current.records[0].value = "origin.example.com".into();
    current.records[1].value = "2001:0db8:0:0:0:0:0:1".into();
    assert_eq!(digest, version(1, 2, 3, "example.com", &current));
    current.records[0].id = "different".into();
    assert_ne!(digest, version(1, 2, 3, "example.com", &current));
}

#[test]
fn readback_checks_all_visible_fields_including_unrelated_records() {
    let old = rr("a", "A", "192.0.2.1");
    let sibling = rr("b", "A", "192.0.2.2");
    let before = list(vec![old.clone(), sibling.clone()]);
    let edit = update("namesilo", &before, rr("a", "A", "192.0.2.3")).unwrap();
    let mut after = list(vec![sibling.clone(), rr("new-id", "A", "192.0.2.3")]);
    assert!(confirmed("powerdns", &before, &after, &edit));
    let wrong_target = list(vec![rr("a", "A", "192.0.2.2"), rr("b", "A", "192.0.2.3")]);
    assert!(!confirmed("powerdns", &before, &wrong_target, &edit));
    assert!(!confirmed("powerdns", &before, &before, &edit));
    for changed in [
        Record {
            ttl: 900,
            ..sibling.clone()
        },
        Record {
            enabled: false,
            ..sibling.clone()
        },
        Record {
            proxied: true,
            ..sibling.clone()
        },
        Record {
            weight: Some(1),
            ..sibling.clone()
        },
        Record {
            remark: "changed".into(),
            ..sibling.clone()
        },
        Record {
            line: "other".into(),
            ..sibling.clone()
        },
        Record {
            priority: Some(1),
            ..sibling.clone()
        },
        old,
    ] {
        after.records[0] = changed;
        assert!(!confirmed("powerdns", &before, &after, &edit));
    }
    after.records.remove(0);
    assert!(!confirmed("powerdns", &before, &after, &edit));
    let deletion = Edit {
        before: Some(sibling),
        after: None,
    };
    assert!(!confirmed("powerdns", &before, &after, &deletion));
    after.records[0] = before.records[0].clone();
    assert!(confirmed("powerdns", &before, &after, &deletion));
}

#[test]
fn readback_allows_provider_defaults_only_on_new_unweighted_rows() {
    let initial = Listing::default();
    let row = rr("", "A", "192.0.2.1");
    let mut create = Edit {
        before: None,
        after: Some(row),
    };
    let mut after = list(vec![Record {
        weight: Some(1),
        ..rr("new", "A", "192.0.2.1")
    }]);
    assert!(confirmed("bt", &initial, &after, &create));
    assert!(confirmed("huawei", &initial, &after, &create));
    assert!(!confirmed("tencenteo", &initial, &after, &create));
    after.records[0].weight = Some(0);
    assert!(!confirmed("tencenteo", &initial, &after, &create));
    after.records[0].weight = Some(1);
    create.after.as_mut().unwrap().weight = Some(0);
    assert!(!confirmed("bt", &initial, &after, &create));
    after.records[0].weight = Some(0);
    assert!(confirmed("bt", &initial, &after, &create));
}

#[test]
fn powerdns_may_advance_only_the_soa_serial_during_a_write() {
    let soa = Record {
        name: "@".into(),
        readonly: true,
        ..rr(
            "1",
            "SOA",
            "ns.example. hostmaster.example. 40 3600 3600 1800 60",
        )
    };
    let before = list(vec![soa.clone()]);
    let create = Edit {
        before: None,
        after: Some(rr("", "A", "192.0.2.15")),
    };
    let mut after = list(vec![soa, rr("new", "A", "192.0.2.15")]);
    after.records[0].value = "ns.example. hostmaster.example. 41 3600 3600 1800 60".into();
    assert!(confirmed("powerdns", &before, &after, &create));
    assert!(!confirmed("aws", &before, &after, &create));
    assert_eq!(diff("powerdns", &before.records, &after.records).len(), 1);
    assert!(diff("powerdns", &before.records, &after.records[..1]).is_empty());
    after.records[0].value = "ns.example. hostmaster.example. 41 3600 3600 1800 61".into();
    assert!(!confirmed("powerdns", &before, &after, &create));
    assert_eq!(diff("powerdns", &before.records, &after.records).len(), 2);
}

#[test]
fn technitium_shares_ttl_but_keeps_individual_comments_and_status() {
    let mut a = rr("1", "A", "192.0.2.1");
    let rows = list(vec![a.clone(), rr("2", "A", "192.0.2.2")]);
    a.remark = "new".into();
    assert!(update("technitium", &rows, a.clone()).is_ok());
    a.ttl += 30;
    assert!(update("technitium", &rows, a).is_err());
    let mut off = rows.records[1].clone();
    off.enabled = false;
    assert!(update("technitium", &rows, off).is_ok());
}

#[test]
fn proxy_ttl_remark_limits_and_weight_groups_are_checked_before_writes() {
    let mut a = rr("", "A", "192.0.2.1");
    a.proxied = true;
    assert_eq!(create("aliyunesa", a.clone()).unwrap().ttl, 0);
    a.id = "a".into();
    let old = list(vec![a.clone()]);
    a.value = "192.0.2.5".into();
    assert!(update("aliyunesa", &old, a.clone()).is_ok());
    a.ttl += 30;
    assert!(update("aliyunesa", &old, a).is_err());
    for (key, limit) in [("baidu", 255), ("huoshan", 16)] {
        let mut target = rr("", "A", "192.0.2.1");
        target.remark = "字".repeat(limit);
        assert!(create(key, target.clone()).is_ok());
        target.remark.push('字');
        assert!(create(key, target).is_err());
    }
    let rows = list(vec![rr("a", "A", "192.0.2.1")]);
    let mut other = rr("", "A", "192.0.2.2");
    other.weight = Some(0);
    assert!(
        plan(
            &spec("tencenteo"),
            &zone(),
            &rows,
            &[Operation::Create { record: other }]
        )
        .is_err()
    );
}

#[test]
fn diff_handles_reordered_ids_shared_sets_and_significant_txt_whitespace() {
    let old = vec![
        rr("a", "TXT", "  txt "),
        rr("b", "A", "192.0.2.1"),
        rr("c", "A", "192.0.2.2"),
        rr("d", "SRV", "1 2 3 srv.example."),
    ];
    let mut new = vec![
        rr("D", "SRV", "1 2 3 SRV.EXAMPLE"),
        rr("C", "A", "192.0.2.2"),
        rr("A", "TXT", "  txt "),
        rr("B", "A", "192.0.2.1"),
    ];
    assert!(diff("powerdns", &old, &new).is_empty());
    new[2].value = "txt".into();
    new[3].ttl += 60;
    let edits = diff("powerdns", &old, &new);
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].before.as_ref().unwrap().id, "a");
    assert_eq!(edits[0].after.as_ref().unwrap().id, "A");
    assert_eq!(edits[1].after.as_ref().unwrap().id, "B");
    let added = diff("powerdns", &[], &new);
    assert_eq!(added.len(), new.len());
    assert!(added.iter().all(|e| e.before.is_none()));
    let removed = diff("powerdns", &old, &[]);
    assert!(removed.iter().all(|e| e.after.is_none()));
}

#[test]
fn audit_hides_txt_challenges_private_metadata_and_comments_but_keeps_ips() {
    for row in [
        rr("id", "TXT", "some token"),
        rr("id", "SPF", "v=spf1 ..."),
        Record {
            name: "_challenge".into(),
            ..rr("id", "CNAME", "token.example")
        },
        rr("id", "CNAME", "abcd.acm-validations.aws."),
        rr("id", "CNAME", "af8d42c3bc64921be5e1f0b1.ca.example.org"),
        rr("id", "unknown", "private"),
    ] {
        let redacted = redacted(&Record {
            remark: "secret note".into(),
            meta: json!({"secret":"secret"}),
            ..row
        });
        assert!(redacted.id.is_empty() && redacted.meta.is_null());
        assert_eq!(redacted.value, "已隐藏");
        assert_eq!(redacted.remark, "已隐藏");
    }
    for row in [
        rr("a", "A", "192.0.2.1"),
        rr("b", "AAAA", "2001:db8::1"),
        rr("c", "CNAME", "origin.example.com."),
    ] {
        assert_eq!(redacted(&row).value, row.value);
    }
}

#[test]
fn remote_panel_binding_and_record_set_scope_are_part_of_preflight() {
    let mut current = list(vec![rr("1", "A", "192.0.2.1"), rr("2", "A", "192.0.2.2")]);
    current.meta = json!({"type":"powerdns","binding":"first","remark":2,"status":true});
    let spec = provider("dnsmgr").unwrap().capabilities(&current);
    assert_eq!(spec.scope, "rrset");
    let mut target = current.records[0].clone();
    target.ttl += 1;
    assert!(
        plan(
            &spec,
            &zone(),
            &current,
            &[Operation::Update { record: target }]
        )
        .is_err()
    );
    let mut rebound = current.clone();
    rebound.meta["binding"] = json!("second");
    assert_ne!(
        version(1, 1, 1, "x", &current),
        version(1, 1, 1, "x", &rebound)
    );
    let edit = Edit {
        before: Some(current.records[0].clone()),
        after: None,
    };
    rebound.records.remove(0);
    assert!(!confirmed("powerdns", &current, &rebound, &edit));
}
