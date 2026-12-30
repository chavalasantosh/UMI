use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Error, Message},
    MaybeTlsStream, WebSocketStream,
};

/// An authenticated stream. Reopen it after a transport failure to replay pending deliveries.
pub struct Live {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
}
impl Gateway {
    pub async fn live(&self) -> Result<Live> {
        let url = format!("{}/live", self.base.replacen("http://", "ws://", 1));
        let mut request = url
            .into_client_request()
            .map_err(|_| Failure::Configuration)?;
        let mut credential = format!("Bearer {}", self.token)
            .parse::<reqwest::header::HeaderValue>()
            .map_err(|_| Failure::Configuration)?;
        credential.set_sensitive(true);
        request.headers_mut().insert("authorization", credential);
        let (socket, _) = tokio::time::timeout(Duration::from_secs(8), connect_async(request))
            .await
            .map_err(|_| Failure::Transport)?
            .map_err(|e| match e {
                Error::Http(r) => Failure::Rejected(r.status().as_u16()),
                _ => Failure::Transport,
            })?;
        Ok(Live { socket })
    }
}
impl Live {
    /// Call continuously. A received frame does not acknowledge its sequence.
    pub async fn recv(&mut self) -> Result<Delivery> {
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(55), self.socket.next())
                .await
                .map_err(|_| Failure::Transport)?
                .ok_or(Failure::Transport)?
                .map_err(|_| Failure::Transport)?;
            match msg {
                Message::Text(v) => {
                    return serde_json::from_str(&v).map_err(|_| Failure::MalformedResponse)
                }
                Message::Ping(_) => self.socket.flush().await.map_err(|_| Failure::Transport)?,
                Message::Pong(_) => {}
                Message::Close(_) => return Err(Failure::Transport),
                _ => return Err(Failure::MalformedResponse),
            }
        }
    }
    pub async fn close(mut self) -> Result<()> {
        self.socket
            .close(None)
            .await
            .map_err(|_| Failure::Transport)
    }
}
