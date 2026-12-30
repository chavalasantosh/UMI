//! A portable inbox bound to one authenticated provider session and binding revision.
use super::*;
#[derive(Clone)]
pub struct Inbox {
    gateway: Gateway,
    id: String,
    revision: i64,
}
#[derive(Deserialize, Debug, PartialEq)]
pub struct Message {
    pub seq: i64,
    pub from: String,
    pub text: String,
    pub stamp: i64,
}
#[derive(Deserialize, Debug, PartialEq)]
pub struct Submission {
    pub seq: i64,
    pub state: String,
}
#[derive(Deserialize, Debug)]
pub struct Contact {
    pub handle: String,
    pub state: String,
}
fn decode<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| Failure::MalformedResponse)
}
impl Gateway {
    /// Claim the handle or reconnect to the same handle. Provider login stays local.
    pub async fn register_id(&self, handle: &str) -> Result<Inbox> {
        self.register().await?;
        let r = self
            .identity(json!({"action":"claim","handle":handle}))
            .await?;
        let id = &r["identity"];
        Ok(Inbox {
            gateway: self.clone(),
            id: decode(id["id"].clone())?,
            revision: decode(id["revision"].clone())?,
        })
    }
}
impl Inbox {
    async fn action(&self, action: &str, mut args: Value) -> Result<Value> {
        args["action"] = json!(action);
        args["id"] = json!(self.id);
        args["revision"] = json!(self.revision);
        self.gateway.identity(args).await
    }
    pub async fn send(&self, to: &str, text: &str) -> Result<Submission> {
        self.send_with_id(to, text, &uuid::Uuid::new_v4().to_string())
            .await
    }
    /// Persist and reuse the same event identifier across uncertain retries.
    pub async fn send_with_id(&self, to: &str, text: &str, event: &str) -> Result<Submission> {
        decode(
            self.action("compose", json!({"handle":to,"text":text,"event":event}))
                .await?,
        )
    }
    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        let home = self.action("home", json!({})).await?;
        if home["identity"]["id"] != self.id || home["identity"]["revision"] != self.revision {
            return Err(Failure::Rejected(409));
        }
        decode(home["contacts"].clone())
    }
    pub async fn accept(&self, from: &str) -> Result<()> {
        self.action("accept", json!({"handle":from})).await?;
        Ok(())
    }
    pub async fn decline(&self, from: &str) -> Result<()> {
        self.action("disconnect", json!({"handle":from})).await?;
        Ok(())
    }
    pub async fn block(&self, from: &str) -> Result<()> {
        self.action("block", json!({"handle":from})).await?;
        Ok(())
    }
    /// Up to 50 pending messages. Persist locally before acknowledging.
    pub async fn receive(&self) -> Result<Vec<Message>> {
        decode(self.action("receive", json!({})).await?["messages"].clone())
    }
    pub async fn acknowledge(&self, m: &Message) -> Result<()> {
        self.action("ack", json!({"handle":m.from,"seq":m.seq}))
            .await?;
        Ok(())
    }
}
