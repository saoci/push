//! Technitium and Spaceship both use structured RDATA. Keep one conversion
//! in each direction so the delete selector matches the record read from DNS.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Technitium,
    Spaceship,
}
impl Format {
    fn field(self, kind: &str) -> DnsResult<&'static str> {
        Ok(match (self, kind) {
            (Self::Technitium, "A" | "AAAA") => "ipAddress",
            (Self::Spaceship, "A" | "AAAA") => "address",
            (Self::Technitium, "NS") => "nameServer",
            (Self::Spaceship, "NS") => "nameserver",
            (Self::Technitium, "TXT") => "text",
            (Self::Spaceship, "TXT") => "value",
            (Self::Technitium, "PTR") => "ptrName",
            (Self::Spaceship, "PTR") => "pointer",
            (Self::Technitium, "CAA") => "flags",
            (Self::Spaceship, "CAA") => "flag",
            (_, "CNAME") => "cname",
            (_, "MX") => "exchange",
            (_, "ALIAS") => "aliasName",
            (_, "ANAME") => "aname",
            (_, "DNAME") => "dname",
            _ => return Err(UNSUPPORTED),
        })
    }

    pub(super) fn parse(self, r: &mut Record, data: &Value) -> DnsResult<()> {
        r.value = match r.kind.as_str() {
            "MX" => {
                r.priority = Some(
                    number(&data["preference"])
                        .and_then(|n| n.try_into().ok())
                        .ok_or(BAD_REPLY)?,
                );
                fqdn_value(string(&data["exchange"])?).into()
            }
            "SRV" => format!(
                "{} {} {} {}",
                number(&data["priority"]).ok_or(BAD_REPLY)?,
                number(&data["weight"]).ok_or(BAD_REPLY)?,
                number(&data["port"]).ok_or(BAD_REPLY)?,
                fqdn_value(string(&data["target"])?)
            ),
            "CAA" => format!(
                "{} {} \"{}\"",
                number(&data[self.field("CAA")?]).ok_or(BAD_REPLY)?,
                string(&data["tag"])?,
                data["value"].as_str().ok_or(BAD_REPLY)?
            ),
            "TXT" => data[self.field("TXT")?]
                .as_str()
                .ok_or(BAD_REPLY)?
                .to_string(),
            kind => {
                if let Ok(field) = self.field(kind) {
                    fqdn_value(string(&data[field])?).into()
                } else {
                    // Never display opaque application configuration or auth
                    // material from server-specific, non-DNS record types.
                    r.readonly = true;
                    r.id = sha256(format!("{}:{}", r.stable_id(), data));
                    "服务商管理的记录".into()
                }
            }
        };
        if r.id.is_empty() {
            r.id = r.stable_id();
        }
        Ok(())
    }

    pub(super) fn encode(self, r: &Record) -> DnsResult<Value> {
        Ok(match r.kind.as_str() {
            "MX" => json!({"exchange":r.value,"preference":r.priority.ok_or(INVALID_VALUE)?}),
            "SRV" => {
                let (priority, weight, port, target) = split_srv(&r.value)?;
                json!({"priority":priority,"weight":weight,"port":port,"target":target})
            }
            "CAA" => {
                let (flags, tag, value) = split_caa(&r.value)?;
                json!({(self.field("CAA")?):flags,"tag":tag,"value":value})
            }
            kind => json!({(self.field(kind)?):r.value}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_specific_fields_round_trip() {
        for format in [Format::Technitium, Format::Spaceship] {
            for (kind, value) in [
                ("MX", "mail.example.com"),
                ("CAA", "0 issue \"example.org; account=one\""),
                ("SRV", "10 5 443 app.example.com"),
                ("TXT", "  multiple | parts  "),
                ("PTR", "dev.example.org"),
            ] {
                let r = Record {
                    kind: kind.into(),
                    value: value.into(),
                    priority: (kind == "MX").then_some(1),
                    ..Record::default()
                };
                let data = format.encode(&r).unwrap();
                let mut read = Record {
                    kind: kind.into(),
                    ..Record::default()
                };
                format.parse(&mut read, &data).unwrap();
                assert_eq!(r.value, read.value);
                assert_eq!(r.priority, read.priority);
            }
        }
    }
}
