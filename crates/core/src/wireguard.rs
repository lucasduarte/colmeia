//! Cliente WireGuard inteiro dentro do processo.
//!
//! Não cria placa de rede, não pede administrador e não muda nada no Windows: o `boringtun` cifra os
//! pacotes, o `smoltcp` faz o papel da pilha TCP/IP e só um socket UDP comum fala com o servidor.
//! Se o túnel cair, as conexões falham: nada aqui sabe sair pela rede do sistema.

use crate::{bail, ensure, t};
use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use boringtun::{
    noise::{Tunn, TunnResult},
    x25519::{PublicKey, StaticSecret},
};
use smoltcp::{
    iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::{
        Socket,
        dns::{self, GetQueryResultError, QueryHandle},
        tcp::{self, RecvError, State},
    },
    wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpProtocol, IpVersion, Ipv4Packet, Ipv6Packet, TcpPacket},
};
use std::{
    collections::VecDeque,
    fmt,
    future::poll_fn,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::UdpSocket,
    sync::Notify,
    task::JoinHandle,
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Passo dos relógios do WireGuard (novas chaves, reenvio do aperto de mão, keepalive).
const TICK: Duration = Duration::from_millis(250);
/// Sem resposta do outro lado por este tempo, a conexão cai. O keepalive precisa caber duas vezes nele.
const DEAD_AFTER: Duration = Duration::from_secs(120);
const KEEP_ALIVE: Duration = Duration::from_secs(45);
/// Tempo para uma conexão já solta pelo aplicativo terminar de enviar e se despedir.
const LINGER: Duration = Duration::from_secs(30);
/// Pausa depois de um erro no socket UDP, para um erro que se repete não virar laço cheio.
const ERROR_PAUSE: Duration = Duration::from_millis(10);
/// Janela de cada conexão: 1 MiB dá uns 80 Mbit/s com 100 ms de ida e volta. Desse tamanho em diante o Windows só
/// ocupa as páginas usadas; um pouco menor, ocuparia o buffer inteiro na criação.
const RX_BUFFER: usize = 1 << 20;
/// Mais que isto piora o envio: numa subida estreita a rajada transborda a fila do roteador e o `smoltcp` se recupera devagar.
const TX_BUFFER: usize = 256 << 10;
const UDP_BUFFER: usize = 4 << 20;
const MAX_DATAGRAM: usize = 65_535;
/// Pacotes por volta em cada sentido; o resto espera nos buffers das conexões.
const BATCH: usize = 256;
const FIRST_PORT: u16 = 49_152;
const PORTS: u16 = 16_384;

#[derive(Clone)]
pub struct Config {
    private_key: [u8; 32],
    public_key: [u8; 32],
    preshared_key: Option<[u8; 32]>,
    /// Nome ou IP, e porta.
    pub(crate) endpoint: (String, u16),
    addresses: Vec<IpAddr>,
    dns: Vec<IpAddr>,
    allowed: Vec<IpCidr>,
    mtu: usize,
    keepalive: Option<u16>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { endpoint, addresses, dns, allowed, mtu, keepalive, .. } = self;
        write!(f, "Config {{ endpoint: {endpoint:?}, addresses: {addresses:?}, dns: {dns:?}, allowed: {allowed:?}, mtu: {mtu}, keepalive: {keepalive:?}, .. }}")
    }
}

/// Lê o texto de um arquivo `.conf` do WireGuard. As mensagens de erro nunca repetem o conteúdo, que pode ser uma chave.
pub fn parse(text: &str) -> Result<Config> {
    let (mut private_key, mut public_key, mut preshared_key, mut endpoint, mut keepalive) = (None, None, None, None, None);
    let (mut addresses, mut dns, mut allowed) = (vec![], vec![], vec![]);
    let (mut mtu, mut peers, mut section) = (1420, 0, String::new());
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_lowercase();
            peers += usize::from(section == "peer");
            continue;
        }
        let (key, value) = line.split_once('=').with_context(|| t!("a linha {} não é \"Nome = valor\"", i + 1))?;
        let (key, value) = (key.trim().to_lowercase(), value.trim());
        let list = value.split(',').map(str::trim).filter(|s| !s.is_empty());
        match (section.as_str(), key.as_str()) {
            ("interface", "privatekey") => private_key = Some(parse_key(value).context(t!("PrivateKey inválida"))?),
            ("interface", "address") => {
                for item in list {
                    let ip = parse_cidr(item).map(|c| c.address()).filter(IpAddress::is_unicast).context(t!("Address inválido"))?;
                    addresses.push(ip.into());
                }
            }
            // O campo também aceita domínios de busca, que aqui não têm uso.
            ("interface", "dns") => dns.extend(list.filter_map(|s| s.parse::<IpAddr>().ok())),
            ("interface", "mtu") => mtu = value.parse().ok().filter(|m| (576..=9000).contains(m)).context(t!("MTU inválido"))?,
            ("peer", "publickey") => public_key = Some(parse_key(value).context(t!("PublicKey inválida"))?),
            ("peer", "presharedkey") => preshared_key = Some(parse_key(value).context(t!("PresharedKey inválida"))?),
            ("peer", "endpoint") => endpoint = Some(parse_endpoint(value).context(t!("Endpoint inválido, use host:porta"))?),
            ("peer", "allowedips") => {
                for item in list {
                    allowed.push(parse_cidr(item).context(t!("AllowedIPs inválido"))?);
                }
            }
            ("peer", "persistentkeepalive") if value.eq_ignore_ascii_case("off") => {}
            ("peer", "persistentkeepalive") => keepalive = Some(value.parse().context(t!("PersistentKeepalive inválido"))?),
            // ListenPort, Table, PostUp… só valem para uma placa de rede de verdade.
            _ => {}
        }
    }
    ensure!(peers < 2, "só é aceito um [Peer] por configuração");
    ensure!(!addresses.is_empty(), "falta Address na configuração");
    ensure!(peers == 0 || !allowed.is_empty(), "falta AllowedIPs na configuração");
    Ok(Config {
        private_key: private_key.context(t!("falta PrivateKey na configuração"))?,
        public_key: public_key.context(t!("falta PublicKey do [Peer] na configuração"))?,
        preshared_key,
        endpoint: endpoint.context(t!("falta Endpoint na configuração"))?,
        addresses,
        dns,
        allowed,
        mtu,
        keepalive,
    })
}

fn parse_key(s: &str) -> Option<[u8; 32]> {
    B64.decode(s).ok()?.try_into().ok()
}

fn parse_cidr(s: &str) -> Option<IpCidr> {
    let (ip, prefix) = s.split_once('/').map_or((s, None), |(ip, p)| (ip, Some(p)));
    let ip: IpAddr = ip.trim().parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let prefix = prefix.map_or(Some(max), |p| p.trim().parse().ok())?;
    (prefix <= max).then(|| IpCidr::new(ip.into(), prefix))
}

fn parse_endpoint(s: &str) -> Option<(String, u16)> {
    let (host, port) = s.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let port = port.parse().ok().filter(|p| *p > 0)?;
    (!host.is_empty()).then(|| (host.to_string(), port))
}

impl Config {
    /// Endereço de origem para falar com `ip`, ou o motivo de o túnel não levar até lá.
    fn source_for(&self, ip: IpAddr) -> Result<IpAddress> {
        ensure!(IpAddress::from(ip).is_unicast() && !ip.is_loopback(), "o endereço de destino não é válido");
        ensure!(self.allowed.iter().any(|c| c.contains_addr(&ip.into())), "o destino está fora dos AllowedIPs");
        let source = self.addresses.iter().find(|a| a.is_ipv4() == ip.is_ipv4());
        Ok((*source.with_context(|| t!("o túnel não tem endereço {}", if ip.is_ipv4() { "IPv4" } else { "IPv6" }))?).into())
    }

    /// Se vale a pena pedir ao DNS endereços desta família.
    fn speaks(&self, version: IpVersion) -> bool {
        self.addresses.iter().any(|a| IpAddress::from(*a).version() == version) && self.allowed.iter().any(|c| c.address().version() == version)
    }
}

pub struct Tunnel {
    conf: Config,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Tunnel {
    pub async fn start(conf: Config) -> Result<Tunnel> {
        let mut link = Link::open(&conf).await?;
        timeout(HANDSHAKE_TIMEOUT, link.handshake()).await.map_err(|_| anyhow::anyhow!(t!("o servidor WireGuard não respondeu")))?;
        let shared = Arc::new(Shared { net: Mutex::new(Net::new(&conf)?), changed: Notify::new() });
        let task = tokio::spawn(drive(link, CloseOnDrop(shared.clone())));
        Ok(Tunnel { conf, shared, task })
    }

    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// `host` é um IP ou um nome; nomes vão para o DNS da configuração, por dentro do túnel.
    pub async fn connect(&self, host: &str, port: u16) -> Result<Stream> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let host = host.trim_matches(['[', ']']);
        let ips = match host.parse::<IpAddr>() {
            Ok(ip) => vec![ip.to_canonical()],
            Err(_) => timeout_at(deadline, self.resolve(host)).await.map_err(|_| anyhow::anyhow!(t!("o DNS do túnel não respondeu")))??,
        };
        // O tempo é dividido entre os endereços do nome, para um que não responde não impedir o seguinte.
        let share = deadline.saturating_duration_since(Instant::now()) / ips.len().max(1) as u32;
        let mut result = Err(anyhow::anyhow!(t!("o DNS do túnel não encontrou o destino")));
        for ip in ips {
            result = timeout(share, self.open(ip, port)).await.unwrap_or_else(|_| bail!("o destino não respondeu pelo túnel"));
            if result.is_ok() {
                break;
            }
        }
        result
    }

    async fn open(&self, ip: IpAddr, port: u16) -> Result<Stream> {
        let source = self.conf.source_for(ip)?;
        // A partir daqui o `Stream` é dono do socket: desistir da espera também o libera.
        let stream = Stream { handle: self.shared.lock().dial(source, IpEndpoint::new(ip.into(), port))?, shared: self.shared.clone() };
        self.shared.changed.notify_one();
        poll_fn(|cx| {
            let mut net = self.shared.lock();
            let closed = net.closed;
            let socket = net.tcp(stream.handle);
            match socket.state() {
                State::SynSent | State::SynReceived => {
                    socket.register_recv_waker(cx.waker());
                    Poll::Pending
                }
                State::Closed if closed => Poll::Ready(Err(anyhow::anyhow!(t!("o túnel foi fechado")))),
                State::Closed => Poll::Ready(Err(anyhow::anyhow!(t!("o destino recusou a conexão")))),
                _ => Poll::Ready(Ok(())),
            }
        })
        .await?;
        Ok(stream)
    }

    /// IPv4 primeiro: é o que todo servidor de VPN leva até a internet. O IPv6 fica para nomes que só têm ele.
    async fn resolve(&self, name: &str) -> Result<Vec<IpAddr>> {
        for (version, kind) in [(IpVersion::Ipv4, DnsQueryType::A), (IpVersion::Ipv6, DnsQueryType::Aaaa)] {
            if self.conf.speaks(version) {
                let found = self.query(name, kind).await?;
                if !found.is_empty() {
                    return Ok(found);
                }
            }
        }
        Ok(vec![])
    }

    async fn query(&self, name: &str, kind: DnsQueryType) -> Result<Vec<IpAddr>> {
        let mut query = {
            let mut net = self.shared.lock();
            let Net { iface, sockets, dns: socket, .. } = &mut *net;
            let socket = socket.context(t!("a configuração não tem um DNS alcançável pelo túnel"))?;
            let started = sockets.get_mut::<dns::Socket>(socket).start_query(iface.context(), name, kind);
            Query { shared: &self.shared, socket, handle: Some(started.ok().context(t!("o nome do destino não é válido"))?) }
        };
        self.shared.changed.notify_one();
        poll_fn(|cx| query.poll(cx)).await
    }
}

/// Consulta em andamento; largada no meio, devolve a vaga.
struct Query<'a> {
    shared: &'a Shared,
    socket: SocketHandle,
    handle: Option<QueryHandle>,
}

impl Query<'_> {
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Result<Vec<IpAddr>>> {
        let Some(handle) = self.handle else { return Poll::Ready(Ok(vec![])) };
        let mut net = self.shared.lock();
        let socket = net.sockets.get_mut::<dns::Socket>(self.socket);
        match socket.get_query_result(handle) {
            Err(GetQueryResultError::Pending) => {
                socket.register_query_waker(handle, cx.waker());
                Poll::Pending
            }
            // `Failed` tanto pode ser um nome que não existe quanto um sem endereço desta família.
            done => {
                self.handle = None;
                Poll::Ready(Ok(done.map(|ips| ips.iter().map(|ip| IpAddr::from(*ip)).collect()).unwrap_or_default()))
            }
        }
    }
}

impl Drop for Query<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle {
            self.shared.lock().sockets.get_mut::<dns::Socket>(self.socket).cancel_query(handle);
        }
    }
}

struct Shared {
    net: Mutex<Net>,
    /// Acorda a tarefa do túnel quando uma conexão tem algo novo para enviar ou abriu espaço na janela.
    changed: Notify,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Net> {
        self.net.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A pilha TCP/IP do perfil. Só fica travada por instantes; a cifra e o UDP trabalham fora da trava.
struct Net {
    iface: Interface,
    sockets: SocketSet<'static>,
    queue: Queue,
    dns: Option<SocketHandle>,
    /// Conexões que o aplicativo já soltou, com o prazo para acabarem sozinhas.
    orphans: Vec<(SocketHandle, Instant)>,
    next_port: u16,
    closed: bool,
}

impl Net {
    fn new(conf: &Config) -> Result<Net> {
        let mut queue = Queue { mtu: conf.mtu, arrived: VecDeque::new(), leaving: VecDeque::new() };
        let mut config = IfaceConfig::new(HardwareAddress::Ip);
        config.random_seed = getrandom::u64()?;
        let mut iface = Interface::new(config, &mut queue, now());
        iface.update_ip_addrs(|list| {
            // Basta um endereço de cada família para abrir conexões.
            for ip in [conf.addresses.iter().find(|a| a.is_ipv4()), conf.addresses.iter().find(|a| a.is_ipv6())].into_iter().flatten() {
                let _ = list.push(IpCidr::new((*ip).into(), if ip.is_ipv4() { 32 } else { 128 }));
            }
        });
        let mut sockets = SocketSet::new(vec![]);
        let servers: Vec<IpAddress> = conf.dns.iter().filter(|ip| conf.source_for(**ip).is_ok()).map(|ip| (*ip).into()).collect();
        let dns = (!servers.is_empty()).then(|| sockets.add(dns::Socket::new(&servers, vec![])));
        Ok(Net { iface, sockets, queue, dns, orphans: vec![], next_port: getrandom::u32()? as u16 % PORTS, closed: false })
    }

    fn tcp(&mut self, handle: SocketHandle) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut(handle)
    }

    fn dial(&mut self, source: IpAddress, target: IpEndpoint) -> Result<SocketHandle> {
        ensure!(!self.closed, "o túnel foi fechado");
        let in_use = |port| self.sockets.iter().any(|(_, s)| matches!(s, Socket::Tcp(s) if s.local_endpoint().is_some_and(|e| e.port == port)));
        let mut ports = (0..PORTS).map(|i| FIRST_PORT + (self.next_port + i) % PORTS);
        let port = ports.find(|p| !in_use(*p)).context(t!("conexões demais abertas no túnel"))?;
        self.next_port = (port - FIRST_PORT + 1) % PORTS;
        let mut socket = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; RX_BUFFER]), tcp::SocketBuffer::new(vec![0; TX_BUFFER]));
        socket.set_nagle_enabled(false);
        socket.set_timeout(Some(DEAD_AFTER.into()));
        socket.set_keep_alive(Some(KEEP_ALIVE.into()));
        socket.connect(self.iface.context(), target, (source, port)).ok().context(t!("o endereço de destino não é válido"))?;
        Ok(self.sockets.add(socket))
    }

    /// Entrega à pilha o que chegou e recolhe o que ela quer enviar. Devolve quanto tempo ela pode esperar.
    fn poll(&mut self, arrived: &mut VecDeque<Vec<u8>>, leaving: &mut VecDeque<Vec<u8>>) -> Option<Duration> {
        self.bury();
        for (_, socket) in self.sockets.iter_mut() {
            // Ao fim do TIME-WAIT o `smoltcp` apaga até o que ainda não foi lido; fechado antes, ele guarda os dados e o fim.
            if let Socket::Tcp(socket) = socket {
                if socket.state() == State::TimeWait {
                    socket.abort();
                }
            }
        }
        self.queue.arrived.append(arrived);
        let now = now();
        self.iface.poll(now, &mut self.queue, &mut self.sockets);
        leaving.append(&mut self.queue.leaving);
        self.iface.poll_delay(now, &self.sockets).map(Into::into)
    }

    /// Remove as conexões soltas que já terminaram e corta as que não têm mais quem as leia ou passaram do prazo.
    fn bury(&mut self) {
        let sockets = &mut self.sockets;
        self.orphans.retain(|(handle, deadline)| {
            let socket = sockets.get_mut::<tcp::Socket>(*handle);
            // Fechado, mas ainda com destino: falta enviar o RST.
            let over = socket.state() == State::TimeWait || (socket.state() == State::Closed && socket.remote_endpoint().is_none());
            if over {
                sockets.remove(*handle);
            } else if socket.recv_queue() > 0 || Instant::now() >= *deadline {
                socket.abort();
            }
            !over
        });
    }
}

fn now() -> smoltcp::time::Instant {
    std::time::Instant::now().into()
}

/// A "placa de rede" do `smoltcp`: duas filas de pacotes IP em memória.
struct Queue {
    mtu: usize,
    arrived: VecDeque<Vec<u8>>,
    leaving: VecDeque<Vec<u8>>,
}

struct Arrived(Vec<u8>);
struct Leaving<'a>(&'a mut VecDeque<Vec<u8>>);

impl Device for Queue {
    type RxToken<'a> = Arrived;
    type TxToken<'a> = Leaving<'a>;

    fn receive(&mut self, _: smoltcp::time::Instant) -> Option<(Arrived, Leaving<'_>)> {
        Some((Arrived(self.arrived.pop_front()?), Leaving(&mut self.leaving)))
    }

    fn transmit(&mut self, _: smoltcp::time::Instant) -> Option<Leaving<'_>> {
        (self.leaving.len() < BATCH).then_some(Leaving(&mut self.leaving))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

impl RxToken for Arrived {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Leaving<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        self.0.push_back(packet);
        result
    }
}

/// O lado de fora: a cifra do WireGuard e o socket UDP até o servidor.
struct Link {
    tunn: Tunn,
    udp: UdpSocket,
    server: SocketAddr,
    out: Vec<u8>,
}

impl Link {
    async fn open(conf: &Config) -> Result<Link> {
        // Só o nome do próprio servidor é resolvido pelo sistema. Com as duas famílias, vale o IPv4, como no cliente oficial.
        let (host, port) = &conf.endpoint;
        let found = tokio::net::lookup_host((host.as_str(), *port)).await.context(t!("o endereço do servidor WireGuard não foi encontrado"))?;
        let server = found.min_by_key(SocketAddr::is_ipv6).context(t!("o endereço do servidor WireGuard não foi encontrado"))?;
        // Sem `connect`: assim o túnel sobrevive à troca de rede do computador.
        let udp = UdpSocket::bind(if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await.context(t!("não foi possível abrir o socket UDP"))?;
        let socket = socket2::SockRef::from(&udp);
        // O padrão do Windows (64 KB) perde pacotes em qualquer rajada.
        let _ = socket.set_recv_buffer_size(UDP_BUFFER).and_then(|_| socket.set_send_buffer_size(UDP_BUFFER));
        let tunn =
            Tunn::new(StaticSecret::from(conf.private_key), PublicKey::from(conf.public_key), conf.preshared_key, conf.keepalive, getrandom::u32()? >> 8, None);
        Ok(Link { tunn, udp, server, out: vec![0; MAX_DATAGRAM] })
    }

    /// Só volta quando o servidor responde; quem chama impõe o prazo.
    async fn handshake(&mut self) {
        if let TunnResult::WriteToNetwork(packet) = self.tunn.format_handshake_initiation(&mut self.out, false) {
            transmit(&self.udp, packet, self.server).await;
        }
        let (mut datagram, mut early) = (vec![0; MAX_DATAGRAM], VecDeque::new());
        while self.tunn.time_since_last_handshake().is_none() {
            tokio::select! {
                received = self.udp.recv_from(&mut datagram) => match received {
                    Ok((n, from)) => self.receive(&datagram[..n], from, &mut early).await,
                    Err(_) => sleep(ERROR_PAUSE).await,
                },
                _ = sleep(TICK) => self.tick().await,
            }
        }
    }

    /// Decifra um datagrama. Os pacotes IP vão para `arrived`; as respostas do próprio protocolo saem na hora.
    async fn receive(&mut self, datagram: &[u8], from: SocketAddr, arrived: &mut VecDeque<Vec<u8>>) {
        let mut input = datagram;
        loop {
            match self.tunn.decapsulate(Some(from.ip()), input, &mut self.out) {
                TunnResult::WriteToNetwork(packet) => transmit(&self.udp, packet, self.server).await,
                TunnResult::WriteToTunnelV4(packet, _) | TunnResult::WriteToTunnelV6(packet, _) => {
                    let mut packet = packet.to_vec();
                    let fin = split_fin(&mut packet);
                    arrived.push_back(packet);
                    return arrived.extend(fin);
                }
                TunnResult::Done => return,
                TunnResult::Err(e) => return tracing::debug!("wireguard: datagrama descartado: {e:?}"),
            }
            // Depois de uma resposta, chamadas vazias entregam os pacotes que esperavam a nova chave.
            input = &[];
        }
    }

    async fn send(&mut self, packet: &[u8]) {
        if let TunnResult::WriteToNetwork(packet) = self.tunn.encapsulate(packet, &mut self.out) {
            transmit(&self.udp, packet, self.server).await;
        }
    }

    async fn tick(&mut self) {
        if let TunnResult::WriteToNetwork(packet) = self.tunn.update_timers(&mut self.out) {
            transmit(&self.udp, packet, self.server).await;
        }
    }
}

/// Tira o FIN de um segmento que também traz dados e o devolve em um pacote só dele.
///
/// O `smoltcp` aceita o FIN mesmo quando os últimos bytes não couberam na janela, e a conexão terminaria "bem" faltando
/// dados. Sozinho, o FIN só vale se tudo antes dele entrou; se não, o outro lado reenvia.
fn split_fin(packet: &mut [u8]) -> Option<Vec<u8>> {
    let version = IpVersion::of_packet(packet).ok()?;
    let (protocol, from, to, start): (_, IpAddress, IpAddress, _) = match version {
        IpVersion::Ipv4 => {
            let ip = Ipv4Packet::new_checked(&packet[..]).ok()?;
            (ip.next_header(), ip.src_addr().into(), ip.dst_addr().into(), ip.header_len() as usize)
        }
        IpVersion::Ipv6 => {
            let ip = Ipv6Packet::new_checked(&packet[..]).ok()?;
            (ip.next_header(), ip.src_addr().into(), ip.dst_addr().into(), ip.header_len())
        }
    };
    if protocol != IpProtocol::Tcp {
        return None;
    }
    let mut tcp = TcpPacket::new_checked(&mut packet[start..]).ok()?;
    let (data, header) = (tcp.payload_mut().len(), start + tcp.header_len() as usize);
    if !tcp.fin() || data == 0 || !tcp.verify_checksum(&from, &to) {
        return None;
    }
    let end = tcp.seq_number() + data;
    tcp.set_fin(false);
    tcp.fill_checksum(&from, &to);
    let mut fin = packet[..header].to_vec();
    match version {
        IpVersion::Ipv4 => {
            let mut ip = Ipv4Packet::new_unchecked(&mut fin);
            ip.set_total_len(header as u16);
            ip.fill_checksum();
        }
        IpVersion::Ipv6 => Ipv6Packet::new_unchecked(&mut fin).set_payload_len((header - start) as u16),
    }
    let mut tcp = TcpPacket::new_unchecked(&mut fin[start..]);
    tcp.set_fin(true);
    tcp.set_seq_number(end);
    tcp.fill_checksum(&from, &to);
    Some(fin)
}

/// Um envio que falha (rede fora do ar, por exemplo) é só um pacote perdido: o TCP de dentro reenvia.
async fn transmit(udp: &UdpSocket, packet: &[u8], to: SocketAddr) {
    if let Err(e) = udp.send_to(packet, to).await {
        tracing::debug!("wireguard: envio falhou: {e}");
    }
}

/// Derruba as conexões quando a tarefa do túnel acaba, seja porque o `Tunnel` foi solto, seja por pânico.
struct CloseOnDrop(Arc<Shared>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let mut net = self.0.lock();
        net.closed = true;
        for (_, socket) in net.sockets.iter_mut() {
            if let Socket::Tcp(socket) = socket {
                socket.abort();
            }
        }
    }
}

/// A única tarefa do túnel: dorme até chegar um datagrama, uma conexão mudar ou um relógio vencer.
async fn drive(mut link: Link, net: CloseOnDrop) {
    let shared = &net.0;
    let mut datagram = vec![0; MAX_DATAGRAM];
    let (mut arrived, mut leaving) = (VecDeque::new(), VecDeque::new());
    let mut next_tick = Instant::now();
    loop {
        if Instant::now() >= next_tick {
            link.tick().await;
            next_tick = Instant::now() + TICK;
        }
        for _ in 0..BATCH {
            match link.udp.try_recv_from(&mut datagram) {
                Ok((n, from)) => link.receive(&datagram[..n], from, &mut arrived).await,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                // No Windows, um "porta inalcançável" de um envio anterior aparece aqui.
                Err(_) => {
                    sleep(ERROR_PAUSE).await;
                    break;
                }
            }
        }
        let wait = shared.lock().poll(&mut arrived, &mut leaving);
        let full = leaving.len() >= BATCH;
        for packet in leaving.drain(..) {
            link.send(&packet).await;
        }
        if full {
            continue;
        }
        let until = wait.map_or(next_tick, |w| next_tick.min(Instant::now() + w));
        tokio::select! {
            _ = link.udp.readable() => {}
            _ = shared.changed.notified() => {}
            _ = sleep_until(until) => {}
        }
    }
}

/// Uma conexão TCP por dentro do túnel.
pub struct Stream {
    shared: Arc<Shared>,
    handle: SocketHandle,
}

impl AsyncRead for Stream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let mut net = self.shared.lock();
        let socket = net.tcp(self.handle);
        let taken = socket.recv(|data| {
            let n = data.len().min(buf.remaining());
            buf.put_slice(&data[..n]);
            (n, n)
        });
        match taken {
            Ok(0) if buf.remaining() > 0 => {
                socket.register_recv_waker(cx.waker());
                Poll::Pending
            }
            Ok(_) => {
                drop(net);
                self.shared.changed.notify_one();
                Poll::Ready(Ok(()))
            }
            Err(RecvError::Finished) => Poll::Ready(Ok(())),
            Err(RecvError::InvalidState) => Poll::Ready(Err(broken())),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let mut net = self.shared.lock();
        let socket = net.tcp(self.handle);
        match socket.send_slice(data) {
            Ok(0) if !data.is_empty() => {
                socket.register_send_waker(cx.waker());
                Poll::Pending
            }
            Ok(n) => {
                drop(net);
                self.shared.changed.notify_one();
                Poll::Ready(Ok(n))
            }
            Err(_) => Poll::Ready(Err(broken())),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    /// Envia o FIN depois do que já foi escrito. A leitura continua até o outro lado encerrar.
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.shared.lock().tcp(self.handle).close();
        self.shared.changed.notify_one();
        Poll::Ready(Ok(()))
    }
}

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionReset, t!("a conexão pelo túnel caiu"))
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut net = self.shared.lock();
        if net.closed {
            net.sockets.remove(self.handle);
            return;
        }
        // Como em qualquer sistema: soltar com dados não lidos corta a conexão; sem eles, ela se despede.
        let socket = net.tcp(self.handle);
        if socket.recv_queue() > 0 {
            socket.abort();
        } else {
            socket.close();
        }
        net.orphans.push((self.handle, Instant::now() + LINGER));
        drop(net);
        self.shared.changed.notify_one();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use smoltcp::wire::UdpPacket;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const ECHO: u16 = 7;
    /// Recebe até o FIN e só então responde quantos bytes vieram e a soma deles.
    const COUNT: u16 = 9;
    /// Envia tantos MB quanto o primeiro byte recebido e encerra.
    const SEND: u16 = 19;
    /// Lê um byte e corta a conexão com o resto por ler (RST).
    const CUT: u16 = 20;
    /// Uma página, para testar com um navegador de verdade.
    const WEB: u16 = 80;
    const MB: usize = 1 << 20;

    /// Servidor WireGuard de verdade, em 127.0.0.1, com serviços TCP e DNS só do lado de dentro do túnel.
    pub(crate) struct Server {
        port: u16,
        dns_queries: Arc<AtomicUsize>,
        tasks: tokio::task::JoinSet<()>,
    }

    fn key(byte: u8) -> (StaticSecret, String, String) {
        let secret = StaticSecret::from([byte; 32]);
        let public = PublicKey::from(&secret);
        (secret, B64.encode([byte; 32]), B64.encode(public.as_bytes()))
    }

    /// `lose`: de quantos em quantos datagramas um se perde, nos dois sentidos (0 = nenhum). `deaf`: quantos ignora no começo.
    async fn server(lose: usize, deaf: usize) -> Server {
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket2::SockRef::from(&udp).set_recv_buffer_size(UDP_BUFFER).unwrap();
        let port = udp.local_addr().unwrap().port();
        let tunn = Tunn::new(key(1).0, PublicKey::from(&key(2).0), Some([9; 32]), None, 1, None);
        let link = Link { tunn, server: udp.local_addr().unwrap(), udp, out: vec![0; MAX_DATAGRAM] };
        let conf = parse(&conf(port).replace("10.9.0.2/32, fd09::2/128", "10.9.0.1, fd09::1")).unwrap();
        let shared = Arc::new(Shared { net: Mutex::new(Net::new(&conf).unwrap()), changed: Notify::new() });
        let dns_queries = Arc::new(AtomicUsize::new(0));
        let mut tasks = tokio::task::JoinSet::new();
        for service in [ECHO, COUNT, SEND, CUT, WEB] {
            for _ in 0..if service == ECHO { 250 } else { 8 } {
                tasks.spawn(listen(shared.clone(), service));
            }
        }
        tasks.spawn(run_server(link, shared, lose, deaf, dns_queries.clone()));
        Server { port, dns_queries, tasks }
    }

    async fn run_server(mut link: Link, shared: Arc<Shared>, lose: usize, mut deaf: usize, dns_queries: Arc<AtomicUsize>) {
        let mut datagram = vec![0; MAX_DATAGRAM];
        let (mut arrived, mut leaving) = (VecDeque::new(), VecDeque::new());
        let mut count = 0;
        let mut lost = || {
            count += 1;
            lose > 0 && count % lose == 0
        };
        loop {
            while let Ok((n, from)) = link.udp.try_recv_from(&mut datagram) {
                if deaf > 0 {
                    deaf -= 1;
                } else if n < 200 || !lost() {
                    link.server = from;
                    link.receive(&datagram[..n], from, &mut arrived).await;
                }
            }
            for answer in arrived.iter().filter_map(|p| dns_answer(p)).collect::<Vec<_>>() {
                dns_queries.fetch_add(1, SeqCst);
                link.send(&answer).await;
            }
            let wait = shared.lock().poll(&mut arrived, &mut leaving);
            for packet in leaving.drain(..) {
                if packet.len() < 200 || !lost() {
                    link.send(&packet).await;
                }
            }
            tokio::select! {
                _ = link.udp.readable() => {}
                _ = shared.changed.notified() => {}
                _ = sleep(wait.unwrap_or(TICK).min(TICK)) => link.tick().await,
            }
        }
    }

    /// Conhece `eco.teste` (IPv4, em maiúsculas ou não) e `seis.teste` (só IPv6); o resto não existe.
    fn dns_answer(packet: &[u8]) -> Option<Vec<u8>> {
        let ip = Ipv4Packet::new_checked(packet).ok().filter(|ip| ip.next_header() == IpProtocol::Udp)?;
        let udp = UdpPacket::new_checked(ip.payload()).ok().filter(|udp| udp.dst_port() == 53)?;
        let query = udp.payload();
        let kind = query[query.len() - 3];
        let data: Option<&[u8]> = match (&query[12..query.len() - 4], kind) {
            (b"\x03eco\x05teste\x00", 1) => Some(&[10, 9, 0, 1]),
            (b"\x04seis\x05teste\x00", 28) => Some(&[0xfd, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
            _ => None,
        };
        let mut dns = query.to_vec();
        dns[2..4].copy_from_slice(&[0x81, if data.is_some() { 0x80 } else { 0x83 }]);
        if let Some(data) = data {
            dns[7] = 1;
            dns.extend([0xc0, 12, 0, kind, 0, 1, 0, 0, 0, 60, 0, data.len() as u8]);
            dns.extend(data);
        }
        let mut out = packet[..28].to_vec();
        out.extend(&dns);
        let len = out.len() as u16;
        let mut reply = Ipv4Packet::new_unchecked(&mut out);
        reply.set_total_len(len);
        reply.set_src_addr(ip.dst_addr());
        reply.set_dst_addr(ip.src_addr());
        reply.fill_checksum();
        let mut inner = UdpPacket::new_unchecked(reply.payload_mut());
        inner.set_len(len - 20);
        inner.set_src_port(53);
        inner.set_dst_port(udp.src_port());
        inner.fill_checksum(&ip.dst_addr().into(), &ip.src_addr().into());
        Some(out)
    }

    async fn listen(shared: Arc<Shared>, service: u16) {
        loop {
            let mut socket = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; MB]), tcp::SocketBuffer::new(vec![0; MB]));
            socket.set_nagle_enabled(false);
            socket.listen(service).unwrap();
            let stream = Stream { handle: shared.lock().sockets.add(socket), shared: shared.clone() };
            poll_fn(|cx| {
                let mut net = shared.lock();
                let socket = net.tcp(stream.handle);
                socket.register_recv_waker(cx.waker());
                if matches!(socket.state(), State::Listen | State::SynReceived) { Poll::Pending } else { Poll::Ready(()) }
            })
            .await;
            tokio::spawn(serve(stream, service));
        }
    }

    async fn serve(mut s: Stream, service: u16) -> io::Result<()> {
        match service {
            ECHO => {
                let (mut r, mut w) = tokio::io::split(&mut s);
                tokio::io::copy(&mut r, &mut w).await?;
            }
            COUNT => {
                let mut all = vec![];
                s.read_to_end(&mut all).await?;
                let sum = all.iter().map(|b| *b as u64).sum::<u64>();
                s.write_all(format!("{} {sum}", all.len()).as_bytes()).await?;
            }
            CUT => return s.read_u8().await.map(|_| ()),
            WEB => {
                let mut head = vec![];
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await?);
                }
                let body = "<title>Pelo túnel</title><h1>Só existe dentro do WireGuard</h1>";
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await?;
            }
            _ => {
                let total = s.read_u8().await? as usize * MB;
                s.write_all(&pattern(total)).await?;
            }
        }
        s.shutdown().await?;
        s.read_to_end(&mut vec![]).await.map(|_| ())
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8).collect()
    }

    fn conf(port: u16) -> String {
        format!(
            "[Interface]\nPrivateKey = {}\nAddress = 10.9.0.2/32, fd09::2/128\nDNS = 10.9.0.1\n\n[Peer]\nPublicKey = {}\nPresharedKey = {}\nAllowedIPs = 10.9.0.0/24, fd09::/64\nEndpoint = 127.0.0.1:{port}\n",
            key(2).1,
            key(1).2,
            B64.encode([9; 32])
        )
    }

    /// Servidor pronto e a configuração que uma pessoa colaria no app.
    pub(crate) async fn ready() -> (Server, String) {
        let s = server(0, 0).await;
        let conf = conf(s.port);
        (s, conf)
    }

    async fn tunnel(server: &Server) -> Tunnel {
        Tunnel::start(parse(&conf(server.port)).unwrap()).await.unwrap()
    }

    async fn echo(s: &mut Stream, data: &[u8]) -> io::Result<()> {
        let mut back = vec![0; data.len()];
        let (mut r, mut w) = tokio::io::split(s);
        let (sent, got) = tokio::join!(w.write_all(data), r.read_exact(&mut back));
        sent.and(got)?;
        assert!(back == data, "o eco voltou diferente");
        Ok(())
    }

    fn open_sockets(t: &Tunnel) -> usize {
        t.shared.lock().sockets.iter().filter(|(_, s)| matches!(s, Socket::Tcp(_))).count()
    }

    async fn wait_all_freed(t: &Tunnel) {
        for _ in 0..100 {
            if open_sockets(t) == 0 {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("{} sockets não foram liberados", open_sockets(t));
    }

    async fn error(t: &Tunnel, host: &str, port: u16) -> String {
        format!("{:#}", t.connect(host, port).await.err().expect("a conexão deveria falhar"))
    }

    #[test]
    fn le_a_configuracao() {
        let c = parse(&format!(
            "\u{feff}# VPN de teste\r\n[INTERFACE]\r\nprivatekey={}\r\nADDRESS = 10.2.0.2/32 , 2a07:b944::2:2/128 # dois\r\nAddress=10.3.0.2\r\nDNS = 10.2.0.1, casa.exemplo\r\nListenPort = 1\r\n\r\n[Peer]\r\nPublicKey = {}\r\nAllowedIPs = 0.0.0.0/0,::/0\r\nEndpoint = [2001:db8::1]:51820\r\nPersistentKeepalive = 25\r\n",
            key(2).1,
            key(1).2
        ))
        .unwrap();
        assert_eq!(c.private_key, [2; 32]);
        assert_eq!(c.public_key, *PublicKey::from(&key(1).0).as_bytes());
        assert_eq!(c.addresses, ["10.2.0.2", "2a07:b944::2:2", "10.3.0.2"].map(|a| a.parse::<IpAddr>().unwrap()));
        assert_eq!(c.dns, ["10.2.0.1".parse::<IpAddr>().unwrap()]);
        assert_eq!((c.allowed.len(), c.mtu, c.keepalive, c.preshared_key), (2, 1420, Some(25), None));
        assert_eq!(c.endpoint, ("2001:db8::1".to_string(), 51820));
        assert_eq!(parse(&conf(1).replace("DNS", "MTU = 1280\nDNS")).unwrap().mtu, 1280);
    }

    #[test]
    fn recusa_configuracao_errada_sem_mostrar_chaves() {
        let good = conf(51820);
        let fails = |from: &str, to: &str| {
            assert!(good.contains(from));
            format!("{:#}", parse(&good.replace(from, to)).unwrap_err())
        };
        assert_eq!(fails("PrivateKey", "Outra"), "falta PrivateKey na configuração");
        assert_eq!(fails("PublicKey", "Outra"), "falta PublicKey do [Peer] na configuração");
        assert_eq!(fails("Endpoint", "Outro"), "falta Endpoint na configuração");
        assert_eq!(fails("AllowedIPs", "Outro"), "falta AllowedIPs na configuração");
        assert_eq!(fails("Address", "Outro"), "falta Address na configuração");
        assert_eq!(fails(&key(2).1, "c2VncmVkbw=="), "PrivateKey inválida");
        assert_eq!(fails(&key(1).2, "segredo!"), "PublicKey inválida");
        assert_eq!(fails("10.9.0.2/32", "10.9.0.2/33"), "Address inválido");
        assert_eq!(fails("fd09::/64", "nada"), "AllowedIPs inválido");
        assert_eq!(fails(":51820", ""), "Endpoint inválido, use host:porta");
        assert_eq!(fails("DNS = ", "DNS "), "a linha 4 não é \"Nome = valor\"");
        assert!(parse(&format!("{good}[Peer]\n")).is_err());
        let shown = format!("{:?}", parse(&good).unwrap());
        assert!(shown.contains("127.0.0.1") && !shown.contains(&key(2).1) && !shown.contains("private") && !shown.contains("[2, 2"), "{shown}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn eco_por_ip_e_por_nome() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        for host in ["10.9.0.1", "fd09::1", "[fd09::1]", "::ffff:10.9.0.1"] {
            echo(&mut t.connect(host, ECHO).await.unwrap(), b"ola").await.unwrap();
        }
        assert_eq!(server.dns_queries.load(SeqCst), 0);
        echo(&mut t.connect("eco.teste", ECHO).await.unwrap(), b"ola").await.unwrap();
        assert_eq!(server.dns_queries.load(SeqCst), 1);
        echo(&mut t.connect("seis.teste", ECHO).await.unwrap(), b"ola").await.unwrap();
        assert_eq!(server.dns_queries.load(SeqCst), 3);
        // `localhost` existe no sistema, mas aqui só vale o que o DNS do túnel diz.
        assert_eq!(error(&t, "localhost", ECHO).await, "o DNS do túnel não encontrou o destino");
        assert_eq!(server.dns_queries.load(SeqCst), 5);
        assert_eq!(error(&t, "nome..ruim", ECHO).await, "o nome do destino não é válido");
        wait_all_freed(&t).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn destinos_que_o_tunel_nao_leva_dao_erro() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        assert_eq!(error(&t, "1.1.1.1", 443).await, "o destino está fora dos AllowedIPs");
        for host in ["127.0.0.1", "0.0.0.0", "224.0.0.1", "::1"] {
            assert_eq!(error(&t, host, ECHO).await, "o endereço de destino não é válido");
        }
        assert_eq!(error(&t, "10.9.0.1", 0).await, "o endereço de destino não é válido");
        let only_v4 = parse(&conf(server.port).replace(", fd09::2/128", "").replace("DNS", "Nada")).unwrap();
        let t = Tunnel::start(only_v4).await.unwrap();
        echo(&mut t.connect("10.9.0.1", ECHO).await.unwrap(), b"ola").await.unwrap();
        assert_eq!(error(&t, "fd09::1", ECHO).await, "o túnel não tem endereço IPv6");
        assert_eq!(error(&t, "eco.teste", ECHO).await, "a configuração não tem um DNS alcançável pelo túnel");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn baixa_e_envia_20_mb_sem_erro() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let expected = pattern(20 * MB);
        let mut s = t.connect("10.9.0.1", SEND).await.unwrap();
        let started = Instant::now();
        s.write_u8(20).await.unwrap();
        let mut got = Vec::with_capacity(expected.len());
        s.read_to_end(&mut got).await.unwrap();
        println!("download: {:.1} MB/s", 20.0 / started.elapsed().as_secs_f64());
        assert!(got == expected, "o conteúdo chegou diferente ({} bytes)", got.len());

        let mut s = t.connect("10.9.0.1", COUNT).await.unwrap();
        let started = Instant::now();
        s.write_all(&expected).await.unwrap();
        s.shutdown().await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        println!("envio: {:.1} MB/s", 20.0 / started.elapsed().as_secs_f64());
        assert_eq!(answer, format!("{} {}", expected.len(), expected.iter().map(|b| *b as u64).sum::<u64>()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn duzentas_conexoes_ao_mesmo_tempo() {
        let server = server(0, 0).await;
        let t = Arc::new(tunnel(&server).await);
        let ready = Arc::new(tokio::sync::Barrier::new(200));
        let started = Instant::now();
        let mut all = tokio::task::JoinSet::new();
        for i in 0..200 {
            let (t, ready) = (t.clone(), ready.clone());
            all.spawn(async move {
                let mut s = t.connect("10.9.0.1", ECHO).await.unwrap();
                ready.wait().await;
                echo(&mut s, &pattern(100_000 + i)).await.unwrap();
            });
        }
        while let Some(done) = all.join_next().await {
            done.unwrap();
        }
        println!("200 conexões com 100 KB cada: {:?}", started.elapsed());
        wait_all_freed(&t).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn quem_encerra_o_envio_continua_lendo() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let mut s = t.connect("10.9.0.1", COUNT).await.unwrap();
        s.write_all(&[1; 5000]).await.unwrap();
        s.shutdown().await.unwrap();
        assert!(s.write_all(b"x").await.is_err());
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer, "5000 5000");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn leitura_lenta_nao_perde_o_fim() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        // Enche a janela até a borda, com o FIN no segmento que não cabe inteiro.
        let mut full = t.connect("10.9.0.1", SEND).await.unwrap();
        full.write_u8(1).await.unwrap();
        // Encerrada pelos dois lados, com a resposta ainda por ler.
        let mut ended = t.connect("10.9.0.1", COUNT).await.unwrap();
        ended.write_all(b"ola").await.unwrap();
        ended.shutdown().await.unwrap();
        // Mais que os 10 s de TIME-WAIT do `smoltcp`.
        sleep(Duration::from_secs(11)).await;
        let mut answer = String::new();
        ended.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer, "3 316");
        let mut got = vec![];
        full.read_to_end(&mut got).await.unwrap();
        assert!(got == pattern(MB), "chegaram {} bytes", got.len());
    }

    /// Um chat sem mensagens e um vídeo pausado, por mais que os 120 s de `DEAD_AFTER`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn conexao_parada_continua_aberta() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let mut chat = t.connect("10.9.0.1", ECHO).await.unwrap();
        echo(&mut chat, b"oi").await.unwrap();
        let mut video = t.connect("10.9.0.1", SEND).await.unwrap();
        video.write_u8(8).await.unwrap();
        let mut start = vec![0; 1000];
        video.read_exact(&mut start).await.unwrap();
        sleep(DEAD_AFTER + Duration::from_secs(15)).await;
        echo(&mut chat, b"ainda aqui").await.unwrap();
        video.read_to_end(&mut start).await.unwrap();
        assert!(start == pattern(8 * MB), "chegaram {} bytes", start.len());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn porta_recusada_e_conexao_cortada_dao_erro_na_hora() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let started = Instant::now();
        let mut s = t.connect("10.9.0.1", CUT).await.unwrap();
        s.write_all(&[1; 5000]).await.unwrap();
        assert_eq!(s.read(&mut [0]).await.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(error(&t, "10.9.0.1", 81).await, "o destino recusou a conexão");
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn chave_errada_do_servidor_nao_conecta() {
        let server = server(0, 0).await;
        let wrong = conf(server.port).replace(&key(1).2, &key(3).2);
        let started = Instant::now();
        let e = Tunnel::start(parse(&wrong).unwrap()).await.err().unwrap();
        assert!(e.to_string().contains("não respondeu"), "{e:#}");
        assert!(started.elapsed() < Duration::from_secs(12));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn aperto_de_mao_perdido_e_reenviado() {
        let server = server(0, 1).await;
        let t = tunnel(&server).await;
        echo(&mut t.connect("10.9.0.1", ECHO).await.unwrap(), b"ola").await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rede_que_perde_pacotes_nao_estraga_os_dados() {
        let server = server(100, 0).await;
        let t = tunnel(&server).await;
        let expected = pattern(2 * MB);
        let started = Instant::now();
        // Um sentido por vez: com `smoltcp` nas duas pontas, perdas nos dois ao mesmo tempo podem travar a conexão (o ACK
        // sai com o número de sequência recuado e é recusado). Sistemas de verdade respondem com o número mais alto.
        let mut s = t.connect("10.9.0.1", SEND).await.unwrap();
        s.write_u8(2).await.unwrap();
        let mut got = vec![];
        s.read_to_end(&mut got).await.unwrap();
        assert!(got == expected, "o conteúdo chegou diferente ({} bytes)", got.len());
        let mut s = t.connect("10.9.0.1", COUNT).await.unwrap();
        s.write_all(&expected).await.unwrap();
        s.shutdown().await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer, format!("{} {}", expected.len(), expected.iter().map(|b| *b as u64).sum::<u64>()));
        println!("2 MB em cada sentido com 1% de perda: {:?}", started.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sockets_liberados_depois_de_300_conexoes() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let mut most = 0;
        for i in 0..300 {
            let mut s = t.connect("10.9.0.1", if i % 3 == 0 { SEND } else { ECHO }).await.unwrap();
            match i % 3 {
                // Larga no meio de um download.
                0 => {
                    s.write_u8(1).await.unwrap();
                    s.read_u8().await.unwrap();
                }
                // Larga sem se despedir.
                1 => echo(&mut s, b"ola").await.unwrap(),
                _ => {
                    echo(&mut s, b"ola").await.unwrap();
                    s.shutdown().await.unwrap();
                    assert_eq!(s.read(&mut [0]).await.unwrap(), 0);
                }
            }
            drop(s);
            most = most.max(open_sockets(&t));
        }
        println!("300 conexões seguidas: no máximo {most} sockets abertos");
        // Desistir no meio da espera também libera: ninguém responde neste endereço.
        assert!(timeout(Duration::from_millis(100), t.connect("10.9.0.99", ECHO)).await.is_err());
        wait_all_freed(&t).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn soltar_o_tunel_encerra_as_conexoes() {
        let server = server(0, 0).await;
        let t = tunnel(&server).await;
        let shared = Arc::downgrade(&t.shared);
        let mut idle = t.connect("10.9.0.1", ECHO).await.unwrap();
        let reading = tokio::spawn(async move { idle.read(&mut [0]).await });
        let mut writing = t.connect("10.9.0.1", ECHO).await.unwrap();
        echo(&mut writing, b"ola").await.unwrap();
        drop(t);
        let ended = timeout(Duration::from_secs(1), reading).await.unwrap().unwrap();
        assert!(ended.is_err(), "{ended:?}");
        assert!(writing.write_all(b"x").await.is_err());
        drop(writing);
        assert_eq!(shared.strong_count(), 0, "sobrou alguém segurando o túnel");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn servidor_que_some_derruba_so_o_tunel() {
        let mut server = server(0, 0).await;
        let t = tunnel(&server).await;
        server.tasks.shutdown().await;
        // Há um eco de verdade neste computador; nada pode chegar a ele.
        let outside = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = outside.local_addr().unwrap().port();
        let started = Instant::now();
        let (by_ip, by_name) = tokio::join!(error(&t, "10.9.0.1", port), error(&t, "eco.teste", port));
        assert_eq!(by_ip, "o destino não respondeu pelo túnel");
        assert!(by_name.starts_with("o DNS do túnel não"), "{by_name}");
        assert!(started.elapsed() < Duration::from_secs(16), "{:?}", started.elapsed());
        assert!(timeout(Duration::from_millis(50), outside.accept()).await.is_err());
    }
}
