# Sharing the sheet on the local network (milestone M11)

Developer document (English). Requirements: SPEC §4.10, §6.2 ("Réseau"), §8; ROADMAP M11 and H4;
`docs/questions.md` Q4 (the user's decision). Builds on [tablet-live-classroom.md](tablet-live-classroom.md)
(`LiveHub`, batches, presentation) and [interface.md](interface.md) (editor, translations, browser stand-in).

```
 tablet ─► LiveHub ── LiveBatch (4 ms) ──► main window, presentation window      (unchanged)
              │
              └── one subscription per viewer ("share:<id>") ── HubFeed (app share/feed.rs: allow list, JSON)
                                                                     │
 editor ── share_show { note } (debounced) ── ShareRuntime ──────────┤
 Home / LiveView ── share_show { live | waiting }                     ▼
                                                     ardoise-share::Share (own thread, tokio current-thread)
                                                       ├─ GET  /              viewer.html  ┐ bytes from the exe's
                                                       ├─ GET  /assets/<file> viewer only ┘ embedded build
                                                       ├─ POST /join          code → HttpOnly cookie
                                                       ├─ GET  /events        Server-Sent Events (read only)
                                                       └─ GET  /paper/<key>   the live page's paper, one picture
                                                                     │  LAN, IPv4, port 8765
                                                                     ▼
                                       other PC: any browser ─ viewer.html (no Tauri): code form,
                                       LiveState + LiveRenderer + ardoise-ink WebAssembly, full screen
```

## Rules

- Everything in [tablet-live-classroom.md](tablet-live-classroom.md) still holds. The tablet's input is never held up
  by the share: sends to viewers never block (bounded queues, a slow viewer is disconnected and reconnects).
- **Only the Ardoise PC sends.** The browser receives; the only thing it sends is the code. No request path ever
  reaches the file system, the library or Tauri's asset resolver: the server looks paths up, verbatim, in a map of
  bytes built when the share starts.
- **Nothing personal leaves the PC**: no library path, note title, tag, file name, monitor name or error message
  is ever in a message (see "What a viewer receives").
- Started by hand, stopped by hand or when Ardoise exits. Never runs `netsh` nor changes any system setting.
- No panic on network input; no `unwrap`/`expect` outside tests; typed errors (`thiserror`) in the crate.
- CRLF files keep CRLF.

## Server: crate `ardoise-share`

Independent of Tauri, tested on Linux with real TCP clients (`crates/ardoise-share/tests/`).

### Choice of the HTTP server

A **minimal HTTP/1.1 server written for this crate on `tokio` (`net`, `io-util`, `time`, `sync`, `rt`, `macros`) and
`httparse`**, instead of a framework:

| Option | In the Windows build today | Effect on the exe | Notes |
|---|---|---|---|
| hyper 1 + hyper-util | no (only in the Linux build, through Tauri's `reqwest`) | +~400 KB | general purpose: keep-alive, chunked bodies, HTTP/2 we do not need |
| axum | no | more | brings hyper, tower, routing |
| tiny_http | no | +~150 KB, 4 crates | one thread per connection; stopping it cleanly is awkward |
| **tokio + httparse** | **yes, both** (`tokio` with these features through btleplug, rmcp and Tauri; `httparse` through `ureq`) | **our code only** | few routes, bounded requests, close after each response |

The server has few routes and answers one request per connection (`Connection: close`), except the event stream,
which stays open. That is a few hundred lines with a very small attack surface: request heads are read with a size
limit and a timeout and parsed by `httparse` (the parser hyper uses), bodies only on `POST /join` with
`Content-Length` ≤ 1 KiB, no chunked request bodies, nothing pipelined is read. Licences: tokio MIT, httparse
MIT OR Apache-2.0, both already listed in `THIRD-PARTY-NOTICES`.

New crates: **`qrcodegen` 1.8** (MIT, Project Nayuki, no dependency, a few tens of KB) for the QR code. `getrandom`
0.4 (MIT OR Apache-2.0) is already in the tree (through `uuid`); the crate depends on it directly for the code and
the tokens. `serde` / `serde_json` as everywhere. On Windows only, `windows-sys` 0.61 (MIT OR Apache-2.0) for one
`setsockopt`, with the feature mio already enables: no new code in the exe. In the tests only, `socket2` 0.6 (MIT
OR Apache-2.0, already in the tree through tokio) for clients bound to other loopback addresses.

### Threads and lifetime

- `Share::start` binds the listener **synchronously** (so a port that cannot be bound is an error at once, after the
  following ports were tried: see "Port choice and fallback"), builds a
  current-thread tokio runtime and runs it on a thread of its own (`ardoise-share`). Each connection is a task.
- `Share::stop` (also on `Drop`): every stream gets the `end` message, every connection is closed, the listener is
  dropped, and the thread is joined (at most 2 s). When `stop` returns, the port is closed: a new connection is
  refused. The app calls it from `share_stop` and from `RunEvent::Exit`.
- Listening: `0.0.0.0:<port>` (all IPv4 interfaces), `port` from `ardoise.toml` (`[share] port = 8765`): the address
  stays the same from one share to the next, and an IT department can open that port. Port 0 (tests) takes a free
  port; `Share::port()` says which. **The rule Windows creates from its firewall prompt is for the program's path**
  (any port), not for the port: moving or renaming the portable `ardoise.exe` brings the prompt back; changing the
  port does not.
- The listening socket is made with tokio's `TcpSocket`. On Windows it gets **`SO_EXCLUSIVEADDRUSE`** before `bind`
  (through `windows-sys` 0.61, whose `Win32_Networking_WinSock` feature mio already compiles; no administrator
  rights needed): while the share listens, no other socket can bind its port, on any address. Microsoft documents
  that without it a socket of the same user that sets `SO_REUSEADDR` may bind the port (for example a single address
  next to our wildcard, and take the connections to it). On Windows 11 our test sees a takeover of the share's own
  address refused even without the option (`WSAEACCES`), and a test cannot bind the wildcard without the firewall
  prompt; a unit test reads the option back from the socket. A share stopped and started again at once still gets
  its port back (tested on Windows: the connections it closed first stay in `TIME_WAIT` without blocking the new
  bind). Elsewhere `SO_REUSEADDR`, as std and mio set it on Unix (a listening port is never shared there).
- Port choice and fallback (Q7, user's decision of 2026-11-02): a program already on the port (the Python helper of
  an MCP server held 127.0.0.1:8765 on the user's PC, which conflicts with our exclusive `0.0.0.0` bind) must not
  stop the share. `ShareConfig::fallback_ports` (the app passes `FALLBACK_PORTS` = 20) is how many ports after
  `port` are tried in order, never past 65535; port 0 is bound once. Each port is **really bound** (no "is it free?"
  check followed by a bind, so nothing can take it in between); only `AddrInUse` and `PermissionDenied` (what
  Windows answers for the ports of Hyper-V / WSL excluded ranges) move on to the next port, any other error ends
  the search. `Share::port()` is the port bound, `Share::requested_port()` the one asked for. Errors:
  `ShareError::PortInUse { port }` (code `sharePortInUse`) when only one port was asked for, and
  `ShareError::NoFreePort { first, last }` (code `shareNoFreePort`) when a range was tried and nothing bound. Neither
  message points to `ardoise.toml`: they point to the setting "Port du partage".
- Limits (a hostile classmate's PC must never keep the projector's PC out; `Limits` in `lib.rs`):
  - **64 connections** at once, **8 per address** (more are closed at once). **16 of the 64 are reserved for the
    addresses that hold a session token** (they joined with the code): the PCs without the code share the other
    48, so a screen that joined always gets back in (reconnection, page reload), whatever they do.
  - When there is no room, one connection is closed for the newcomer, never an event stream: the oldest one that
    has not sent its request head yet, if it is of the newcomer's own address or of an address that holds more
    slots; else the oldest request of the address that holds the most slots, if it holds **at least two more** than
    the newcomer's (fair share); a newcomer from an address with a token first takes the slot of the oldest
    connection without one. Otherwise the newcomer is closed at once. So PCs that hold their slots with requests
    they never finish (an asset they never read, a `/join` body that never comes) and reconnect at once lose a slot
    to every newcomer that holds fewer, and never take it back (addresses that hold about as many never swap
    slots): the projector loads the page while it holds fewer than they do, and its connections are never theirs
    to take. The age of a connection plays no part: a PC that recycles its connections every second gains nothing.
  - Known limit: PCs without the code that use **48 addresses or more**, one slot each, leave no address holding
    two more than a newcomer: a browser that has not joined yet is then closed at once (one that has joined uses the
    reserved slots). A laptop takes that many addresses only with administrator rights and a network that lets it.
  - **32 event streams** and **4 per address** (more get `503` + `Retry-After: 5`). An address opens at most **8
    streams in a row, then one every 2 s** (`StreamRate`, a token bucket; more get `503` with `Retry-After`, the
    seconds until the next): each new stream makes the app copy and serialise the whole page under the live hub's
    lock. The viewer opens one stream per page load; after a cut it retries after 0.5 s, 1, 2, 4, then every 5 s
    (its count starting again after each stream that opens) and treats `503` as "retry in 5 s": a viewer whose
    stream is cut over and over gets 8 quick reconnections, then about one every 2 s, with a 5 s wait after a
    refusal. A holder of the code looping on reconnections makes the app copy the page at most every 2 s per
    address.
  - The first byte of a request within 20 s, its head (16 KiB) within 30 s of the connection (and the body of
    `/join`, 1 KiB), 32 headers. 20 s is longer than browsers keep a connection opened ahead of a request (Chrome:
    10 s): with 3 s, Chrome on Android sent its request on such connections just as the server closed them, retried
    twice and gave up (`ERR_TOO_MANY_RETRIES`, 2026-11-03). A waiting connection takes no room from others: it is
    the first closed to make room. A first byte that is not a letter is no HTTP request — above all a browser
    trying `https://` (a TLS handshake starts with 0x16) — and is closed at once, so that the browser falls back
    to `http://` without waiting; **an answer written as the client reads it**, each 64 KiB within 15 s and the whole
    within 5 minutes (`Limits::stall`, `Limits::paper_answer`, as the picture of a live page's paper, see "The paper of a
    live page"): the largest file, the WebAssembly module of about 2.7 MB, needed more than 4 Mbit/s to go within the 5 s
    allowed before (2026-11 audit), and a viewer on a slow Wi-Fi was left without any stroke,
    then the browser closes first (the server waits up to 2 s, see "Through a school's filtering proxy"). A head is parsed again only when a blank line may have arrived.
    `TCP_NODELAY` on every socket (no Nagle delay on the stream).

### Routes

The only `(method, path)` pairs that exist; the query string is ignored, nothing is percent-decoded or normalised.
**Any other request gets `404`** (also another method on a known path).

**`Host` first.** A request whose `Host` header does not name the share gets **`421 Misdirected Request`** before
any route, and is not counted as an attempt: the share's names are an IPv4 address (any: the PC may have several),
`localhost`, and on Windows this computer's name (`COMPUTERNAME`, used only if it is a single label of letters,
digits and `-`), each with the share's port or without a port. A page of another site whose DNS name was pointed at
this PC (DNS rebinding), opened in the projector's own browser, names its own host: it can neither spend the
attempts of that address nor take its slots with requests that count as same-origin. No `Host` header (not a
browser: browsers always send one) is accepted; two are refused. Other names of the PC (a DNS name with a suffix,
`<name>.local`) are refused too: the panel shows addresses, the guide says to type one.

| Request | Answer |
|---|---|
| `GET /` | `viewer.html` |
| `GET /assets/<file>` | that viewer asset, if `/assets/<file>` is a key of the asset map; else 404 |
| `POST /join` | body `{"code":"K7M Q2X"}` (JSON). Right code: `200` `{"joined":true}` (a body with its length: a `204`, which has none, held the browser 2 minutes behind a school's filtering proxy) + `Set-Cookie: ardoise_share=<token>; Path=/; HttpOnly; SameSite=Strict`. Wrong: `403` `{"error":"wrongCode","remaining":n}`. Too many attempts: `429` + `Retry-After: s`, `{"error":"tooManyAttempts","retryAfter":s}`. Bad request (no JSON, too long, chunked): `400` / `413`. `Content-Type` other than `application/json`: `415`; an `Origin` header other than `http://<Host>` (the `Host` already checked, see above): `403` `{"error":"badOrigin"}` (a page of another site cannot spend the attempts of the projector's browser); neither counts as an attempt |
| `GET /events` | valid cookie: `200`, `text/event-stream`, the stream (below). Missing or unknown token: `401`. Too many streams, or this address opened streams too often: `503` + `Retry-After` |
| `GET /paper/<key>` | valid cookie and `<key>` the key of the only picture held that is shown now: `200`, `image/png`, `Content-Length`, `Cache-Control: no-store`, the PNG (see "The paper of a live page"). Missing or unknown token, whatever the key: `401`. Any other key, or nothing to fetch now: `404`. The key is compared as it is: nothing is decoded, no file is behind it |

Headers of every answer: `Connection: close`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
`Cache-Control: no-store` (assets: `public, max-age=31536000, immutable`, their names carry a hash). `viewer.html`
also gets `Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'
'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; base-uri 'none'; form-action 'none';
frame-ancestors 'none'` and `X-Frame-Options: DENY`. Content types come from the asset map.

### Assets

`Assets` is a map from the request path (`/` is stored as `/`, the others as `/assets/<file>`) to
`Asset { content_type, bytes: Arc<[u8]> }`, built by the app when the share starts (below) or by the tests from
bytes. The server only ever does `map.get(path)`: `/assets/../x`, `/assets/%2e%2e/x`, `//assets/x`, `/assets\x`,
`/ASSETS/x`, `/assets/x?y` (query ignored → `/assets/x` if it exists), `/index.html`, `/viewer.html`,
`/_ardoise/…` are not keys, so 404. The tests check these and more.

### Access: code, token, attempts

- **Code**: 6 characters drawn uniformly (rejection sampling on `getrandom` bytes) from the 31 unambiguous symbols
  `ABCDEFGHJKMNPQRSTUVWXYZ23456789` (no `0 O 1 I L`): 31⁶ ≈ 8.9 × 10⁸ codes. New for each share. Shown as two
  groups of three (`K7M Q2X`); the page accepts it in any case, with or without spaces or a dash.
- **Client**: what the attempts and the tokens are counted for. A browser straight on the network is its IP address.
  A request that came through a proxy and names the PC it is forwarded for is the pair (proxy's address, PC's
  address); one through a proxy that names no PC is the proxy's address, as a browser would be (see "Behind a proxy"
  below).
- **Token**: 32 random bytes in hex, one per successful join, valid until the share stops; at most 8 per client
  (a client's new join forgets its own oldest, never another client's), 128 per connection address whatever PCs it
  names, and 256 in all. When an address is at its 128, or the whole at 256, the oldest token of the client that
  holds the most, of the address that holds the most, is forgotten: a client with a single token, the projector,
  keeps it while others hold several. Compared in constant time. An address that holds a token (for any of its
  clients) may use the reserved connection slots (above).
- **Attempts**, per client: at most **5 wrong codes in 5 minutes**; the 6th attempt (right or wrong) within the
  window gets `429` with the seconds until the client's oldest wrong code is 5 minutes old. A right code clears that
  client's wrong codes, never those of the other PCs behind the same proxy. Each connection address also has at most
  **40 wrong codes in 5 minutes** in all, whatever PCs its requests name (below). The records are kept per
  connection address (each wrong code with the PC it was typed for, at most 40 that still count), at most 4 096
  addresses: when all have running records, nothing is evicted and a new address gets `429` until the first record
  expires (cycling through addresses gains nothing). **Nearby addresses have room of their own**: an address on the
  same /24 network as one of this PC's addresses (found at share start by `addresses::local_ipv4()`), or one of the
  first 64 addresses that joined (its record then moves to that table with what it holds), keeps its record in a
  second table that is never full by construction (at most 254 addresses per address of this PC, plus 64). PCs with
  thousands of addresses elsewhere on a large network therefore cannot keep the projector of the classroom's
  network from typing the code; nearby addresses still have their limits. A classmate's PC can lock itself out,
  never the projector's PC, as long as the two are not one client: straight on the network, or behind a proxy that
  names its PCs. Behind a proxy that names no PC, every PC behind it is one client, as before.
- **Behind a proxy** (decided by the user on 2026-11-26, Q28, knowing the risk). At school every browser goes through
  the filtering proxy, even to a local address (see "Through a school's filtering proxy"): the share saw one address
  for the whole school, so a pupil who typed five wrong codes kept the projector's PC from typing the code for five
  minutes, and the ninth join through the proxy forgot the oldest token, perhaps the projector's. Now a request that
  says it came through a proxy is counted for the PC the proxy names:
  - **The header read**: `X-Forwarded-For` when the request has one, else `Forwarded: for=` (RFC 7239). Several
    lines of a header are one list, in order. The nearest proxy writes its entry **last**, after any the browser
    sent (MDN "X-Forwarded-For", RFC 7239 §4): only that last entry is read, so a browser behind an honest proxy
    cannot choose its own. `X-Forwarded-For` first: a `Forwarded` header made up next to the one the proxy adds is
    never read. Who adds what (read in their sources and documentation, 2026-11-26): squid appends its client's
    address to `X-Forwarded-For` by default (`forwarded_for on`) and adds `Via`; e2guardian 5.5 adds no `Via`, and adds
    an `X-Forwarded-For` line of its own, after the browser's lines, only when its option `addforwardedfor` (formerly
    `forwardedfor`, off by default) is on **and** the request goes through its upstream proxy, not straight to the
    server (`HTTPHeader::out`, `isdirect`). Since the padding for proxies worked at school (one of the three headers
    arrived), another proxy, most likely a squid, is probably on the way, or e2guardian adds its line; whether the
    school's filter names the PCs is not known (H4 looks at it, the journal says it).
  - **Two proxies on one machine**: e2guardian handing each request to a squid on the same router gives
    `<PC>, 127.0.0.1` (squid appends its client, e2guardian, at a loopback address). A loopback last entry can only
    be written by a proxy whose client runs on its own machine, never for a browser elsewhere: such entries are
    skipped from the end, and the one before is the PC (`http::nearest_pc`; that the school's filter is built so is
    (supposé)). An entry before them that is no address names no PC; only loopback entries are a browser on the
    proxy's own machine.
  - **The value**: an IPv4 or IPv6 address, with or without a port, brackets or quotes; an IPv4 address written as
    IPv6 is the IPv4 address. The last entry is parsed only if it holds 64 bytes at most
    (`http::MAX_FORWARDED_ADDRESS`); anything else (empty, `unknown`, `_hidden`, a name, not UTF-8, longer) names no
    PC, and the request counts for the connection's address. The header's text is never kept: the key is the parsed
    address (16 bytes at most).
  - **The risk accepted**: a client can make up the header. A pupil's PC on the network that sends its own
    `X-Forwarded-For` straight to the share, or a browser behind a proxy that adds no such header, names whatever PC
    it likes, so it gets fresh attempts and tokens for each name. **The net**: per connection address, 40 wrong codes
    in 5 minutes (eight PCs' five; a class of about thirty behind the school's proxy, a few of whom mistype the code
    once, stays far below it; past it every PC behind that address waits, the right code too, with the seconds until
    the address's oldest wrong code expires) and 128 tokens (half of the 256: four classes of thirty in one share
    with room to rejoin; a client that names a new PC at each join holds the most under its own address and loses its
    own tokens). The memory stays bounded whatever the names: one record per connection address of at most 40 wrong
    codes, and 256 tokens.
  - **Known limits**: through one proxy, more than 128 PCs each holding a single token push out the oldest (perhaps
    the projector's, which then asks for the code at its next reconnection); eight pupils typing their five wrong
    codes in the same five minutes make the whole school wait. The connection limits (8 at once, 4 event streams and
    the stream rate per address) are still per connection address: a connection is counted before its request is
    read, and the stream limits were not part of this decision.
- **Brute force**: the code changes at each share; it is one of 31⁶ = 887 503 681. With N addresses, at most 5·N
  tries per 5 minutes (60·N an hour) when they name no PC, 40·N when they make up a PC at each try (480·N an hour):
  100 PCs trying all the time make 6 000 tries an hour, about 1 chance in 148 000, or 48 000 an hour making up names,
  about 1 chance in 18 500. One address alone making up names: 480 an hour, 1 chance in 1.8 million. However many
  addresses an attacker has, the two tables hold at most 4 096 + 254 per address of this PC + 64 running records:
  at most 4 414 × 480 ≈ 2.1 million tries an hour, about 1 chance in 420 per hour of share (an attacker with
  thousands of addresses on the network, which needs administrator rights and a network that lets it, making up a
  PC at each try; 1 chance in 3 350 before 2026-11-26, when an address was always one client).
- The page and its assets are public (they are the GPL viewer, no data); only `/events` and `/paper/<key>` need the
  token.

### The event stream

`text/event-stream`, one SSE message per server message: `data: <JSON on one line>\n\n`; a comment `: ping\n\n`
every 15 s (a dead connection is found and dropped); `retry: 2000` at the start. No event ids: a viewer that
reconnects gets a fresh snapshot. Messages (`type` field; TypeScript in `app/ui/src/lib/share.ts`):

| Message | Meaning |
|---|---|
| `{"type":"waiting"}` | the Ardoise PC shows nothing to share: waiting screen |
| `{"type":"live","reset":bool,"batch":LiveBatch}` | a batch of live mode, as the presentation window gets it (stripped, see below). `reset: true` on the first batch of a subscription: it starts with a snapshot, the viewer starts again from it |
| `{"type":"livePaper","key":string,"version":string,"tone"?:Rgb}` | the paper of a live page that is not plain (a template, a texture, a background image or page of a PDF: a resumed sheet's, or chosen in the live window's Page and Fond tabs since M17) can be fetched at `/paper/<key>`; it is drawn under the strokes while the page's snapshot has `paperKey` = `key`. `version` is a digest of its bytes: the same `key` and `version` are the picture already fetched. Never inside a batch, right after the snapshot of each subscription, and when the paper changes. A page with plain paper (blank template, no texture, no image) never gets one (see "The paper of a live page") |
| `{"type":"note","page":SharedPage,"background":string\|null,"tone":Rgb\|null}` | the whole page of the note open in the editor; `background`: the paper (template, texture, background image) as a PNG data URL, `null` when it is plain paper (the paper colour is drawn); `tone`: what its image makes of the ink (`[r, g, b]`, below), `null` when the paper alone decides |
| `{"type":"noteStrokes","strokes":Stroke[]}` | strokes added at the end of the page last sent (the common case while writing in the editor) |
| `{"type":"pause","paused":bool}` | the share is paused (the image is frozen; the viewer shows a discreet badge) or resumed |
| `{"type":"end"}` | the share stops: the viewer closes the stream and shows "sharing ended" |

`SharedPage = { id, page: PageSize, background: Background, layers: Layer[], strokes: Stroke[] }` (the `Note`
shapes of `note.ts`; layer names are emptied, the viewer only needs `visible`; strokes of a hidden layer are left out;
`paperImage` tells where the picture of its paper holds an image, below). A `note` message **without**
`background` (sent to the viewers already showing a note, when only the page changed; it has no `tone` either) keeps the
paper shown and its tone: the picture, which may weigh megabytes (texture, background image), goes only when the paper changes, to a viewer that
joins, and when the viewers come back from another content.

### Content, always chosen by the Ardoise PC

The crate keeps what is shown (`Shown::Waiting | Live | Note`), the last note message, and whether it is paused:

- `show_waiting()`: every viewer gets `waiting`.
- `show_note(NoteUpdate { full, change })`: `full` is the complete `note` message, kept for viewers that join later;
  `change` (optional) is relative to the previous `show_note`: the strokes added (`NoteChange::Strokes`, a `noteStrokes`
  message) or the whole page without its paper (`NoteChange::Page`). Viewers already showing the previous note get
  `change` when given, else `full`; switching from another content always sends `full`.
- `show_live()`: every viewer is handed to the `LiveFeed` (`start`), which sends it a first batch starting with a
  snapshot (`reset: true`), then every batch. Leaving live mode calls `LiveFeed::stop` for each viewer.
- `show_live_paper(paper)`: the picture of the live page's paper (`LivePaper { key, png }`), `None` on plain paper (see
  "The paper of a live page"). Recorded; the viewers following live mode are told at once. It goes when live mode is left,
  and one given out of live mode is ignored: made late for the lesson before, it must not be the next one's. The feed gives
  it again when live mode comes back (below).
- **A viewer that connects** gets what is shown: `waiting`, the last `full` note message, or a live subscription
  (snapshot, then the paper if any, then increments). **Late joiners therefore get a snapshot, then increments**, in
  every case.
- **Pause** (`set_paused(true)`): live viewers are stopped (`LiveFeed::stop`); the frozen image is what is shown at
  that moment: for live mode `LiveFeed::freeze()` (the session as one batch starting with a snapshot, sent with
  `reset: true` to every viewer so that all show the same frozen frame), for a note its last `full`, else
  `waiting`; then `pause` true. Viewers joining during the pause get the frozen image (with the paper it had, between
  the image and the badge) and `pause` true. Content changes during the pause are recorded and sent nowhere, a new
  paper included. `set_paused(false)`: `pause` false, then the current content as for a new viewer (live: a new
  subscription with a fresh snapshot, then the paper).
- **Queues**: each viewer has a bounded queue (1 024 messages). A send never blocks; a full queue disconnects that
  viewer (`LiveViewer::send` returns `Err`, the hub drops the subscription), and the browser reconnects and gets a
  fresh snapshot. This keeps the hub's flusher thread free whatever a viewer's network does.
- **A whole page of a note replaces what the queue still holds of a note** (`Viewer::push_page`): an undo, an erased stroke
  or a move sends the page again, about 1 MB for a dense note, up to three times a second, which thirty phones on one Wi-Fi
  or a projector on a slow link do not take in time. The `note` and `noteStrokes` messages not yet taken by the stream are
  dropped (the others stay, in their order), so a slow viewer is behind by the messages being written and one page, never by
  every state in between. A page without its paper means "keep the paper shown": when a dropped message carried the paper,
  the viewer would never get it, so it gets `full` instead. A paper already taken by the stream arrives (or the stream ends,
  and the reconnection starts from `full`), so the page goes without it.
- **Writing a stream**: each 64 KiB must go within 15 s (`Limits::stall`), whatever the message weighs. A viewer that
  stopped reading is gone after that; one that reads slowly goes on, up to the limits of its queue. It used to be 15 s for
  a whole message: see "The paper of a live page" for what that did to a large one.

### Public API (fixed in the contracts commit; changes only with a reason in the report)

```rust
pub struct ShareConfig { pub bind: Ipv4Addr /* UNSPECIFIED */, pub port: u16, pub fallback_ports: u16 /* 20 */, pub code: Option<String> /* tests */ }
pub struct Asset { pub content_type: String, pub bytes: Arc<[u8]> }
pub type Assets = HashMap<String, Asset>;           // "/" and "/assets/<file>"
pub enum Shown { Waiting, Live, Note }              // serde camelCase
pub struct ShareStatus { pub port: u16, pub code: String, pub viewers: usize, pub paused: bool, pub shown: Shown }
pub struct NoteUpdate { pub full: String, pub change: Option<NoteChange> }
pub enum NoteChange { Strokes(String), Page(String) }                    // complete JSON messages
pub struct LivePaper { pub key: String, pub png: Arc<[u8]> }             // what /paper/<key> answers
pub trait LiveFeed: Send + Sync + 'static {
    fn start(&self, viewer: LiveViewer);            // first batch: a snapshot; then every batch
    fn stop(&self, viewer: u64);
    fn freeze(&self) -> Option<String>;             // LiveBatch JSON starting with a snapshot
}
#[derive(Clone)] pub struct LiveViewer { .. }       // id(), send(&self, batch_json: &str) -> Result<(), ViewerGone>
pub type OnChange = Box<dyn Fn(ShareStatus) + Send + Sync>;
impl Share {
    pub fn start(config, assets, feed: Arc<dyn LiveFeed>, on_change: OnChange) -> Result<Share, ShareError>;
    pub fn port(&self) -> u16; pub fn requested_port(&self) -> u16; pub fn code(&self) -> String; pub fn status(&self) -> ShareStatus;
    pub fn show_waiting(&self); pub fn show_live(&self); pub fn show_note(&self, update: NoteUpdate);
    pub fn show_live_paper(&self, paper: Option<LivePaper>);   // not from a LiveFeed method, nor the hub's flusher
    pub fn set_paused(&self, paused: bool); pub fn stop(&self);
}
pub fn format_code(code: &str) -> String;           // "K7MQ2X" → "K7M Q2X"
pub mod addresses { pub fn local_ipv4() -> Vec<Ipv4Addr>; }
pub mod qr { pub struct QrCode { pub size: u32, pub path: String } pub fn qr_code(text: &str) -> Option<QrCode>; }
```

`LiveFeed` methods may be called with the crate's lock held: they must not call back into `Share`.
`LiveViewer::send` never takes that lock (it only pushes to the viewer's queue). `on_change` is called (outside the
lock) when the number of viewers, the pause or what is shown changes.

### Addresses and QR code

- `addresses::local_ipv4()`: the IPv4 address of the interface with the default route, found by "connecting" a UDP
  socket to a public address (a routing lookup: no packet is sent), then the same for the private ranges
  (`10.x`, `172.16–31.x`, `192.168.x`) in case the LAN has no gateway; loopback, `0.0.0.0` and link-local
  `169.254.x` are dropped, duplicates removed, **private addresses first** (RFC 1918), then the others. No
  dependency, no `unsafe`, the same code on Windows and Linux. Virtual adapters (WSL, Hyper-V) are not listed
  unless the route goes through them, which avoids proposing an address the other PC cannot reach.
- `qr::qr_code(text)`: `qrcodegen`, error correction Medium, no border (the interface adds the quiet zone);
  `path` is SVG path data, one `M x y h1v1h-1z` per dark module, drawn in a `viewBox="0 0 size size"`.
- The QR code holds the first address only (`http://192.168.1.23:8765/`), never the code: the page asks for it
  (SPEC §4.10).
- The server listens on every interface, so it goes on answering when the PC changes networks (another Wi-Fi, a wake in
  another room with another DHCP address), at the new address. `share_status` therefore looks at the addresses again
  (routing lookups only) and, when they changed, makes the QR code again and tells every window; the panel asks when it opens
  and every 5 s while it is open.

## App: `app/src-tauri/src/share.rs`

### Settings

`ardoise_core::settings::ShareSettings` (`[share]`, shared by every PC, unknown keys kept): `port: u16` (default
8765; 0 or a missing value loads as 8765).

**The port of this PC.** `ardoise.toml` sits next to the portable `ardoise.exe`, in a folder (Nextcloud) that several
PCs share, and a conflict on a port belongs to one PC. So the port found by the fallback is kept in this machine's
table, `[machines."<NAME>"] share_port = 8766` (`MachineSettings::share_port`), and `[share] port` stays the shared
default. The effective port (`Settings::share_port_for(machine)`) is this machine's `share_port` if set, else
`[share] port`, else 8765. A zero, out of range or mistyped value of either loads as unset (the rest of the file is
still read); writes go through the usual atomic `SettingsStore::update`, which re-reads the file first, so the
sections of the other PCs and the unknown keys are kept. `share_start` asks for the effective port; when the share
bound another one it writes that one as this machine's `share_port` (a settings file that cannot be written is only
logged: the share runs). The settings screen sets the same key (`set_share_port`, 1024 to 65535; the next share uses
it; a running share keeps its port).

Test-only environment variable **`ARDOISE_SHARE_LOOPBACK=1`**: the
server listens on `127.0.0.1` instead of `0.0.0.0` (the e2e journeys: no firewall prompt, no firewall rule left
for each temporary copy of the exe).

### Viewer assets from the executable

`lib.rs` takes the embedded assets out of `tauri::generate_context!()` (`Context::set_assets`) and puts them back
wrapped in an `Arc` (`ShareAssets`, a delegating `tauri::Assets`), so the share reads them **by exact key, without
Tauri's resolver** (which percent-decodes paths and falls back to `index.html`). At share start
`viewer_assets(get)` reads `/.vite/manifest.json` (Vite's build manifest, `build.manifest: true`), takes the
entry `viewer.html` and, recursively, its `file`, `css`, `assets` and `imports` (the shared chunks, the stylesheet,
`ardoise_ink-*.wasm`), and copies those files into the `Assets` map (`viewer.html` under `/`). A missing manifest,
a missing WebAssembly module in that closure (the viewer would draw no stroke), or a missing file (a development build that loads the interface from the dev server) is `shareUnavailable`. Content types by
extension (`html`, `js`, `css`, `wasm`, `svg`, `png`, `woff2`, else `application/octet-stream`). Done once per
share start, a few hundred KB.

### What a viewer receives (`HubFeed`, stripping)

`HubFeed { hub: Arc<LiveHub> }` implements `LiveFeed`:

- `start(viewer)`: `hub.subscribe("share:<id>", ShareSink)`: the hub's own per-window queue, so a viewer is a
  subscriber like a window and the pipeline is the presentation window's (no second one). Its first batch starts
  with the snapshot and the stroke in progress, exactly as for a window.
- `stop(id)`: `hub.unsubscribe("share:<id>")`. `freeze()`: `hub.current_events()` (new: the snapshot and the stroke
  in progress, taken under the hub's lock) as one batch.
- `ShareSink::send(batch)` writes the batch from an **allow list** (`batch_json`: `SharedEvent`, `SharedSnapshot`,
  `SharedLivePage` in `share/feed.rs`, borrowed views of the hub's types) and calls `viewer.send`; an `Err` drops
  the subscription (the hub's existing rule). A field added later to `LiveSnapshot` or `Note` therefore never
  reaches a browser until it is added there on purpose. `saved`, `saveFailed` and `sheetForked` events are left out
  (library paths, system messages); in a snapshot `saved` = `[]`, `presentation` = `null`, `origin` =
  `{"kind":"ardoise"}`, and the page keeps only what is drawn: `id` (a digest salted at each run, `viewer_page_id`, not the note's), `page`, `background`, `layers` (names emptied),
  `strokes`; `created` and `modified` are 0 (a resumed note keeps its date on the PC). Strokes of a hidden layer are left out here as in `SharedPage` (a teacher hides an "answers" layer to
  keep it to themselves); the layer list stays whole so that stroke indices stay valid. The background image's
  description (file name, PDF page, place) is not sent either: only `paperKey`, next to the page, when the paper is not
  plain, and `paperImage` when its picture holds an image (below). `strokesEdited` (M12) carries only `pageIndex`, `removed`, `inserted`, `recoloured`, numbered as in the
  viewer's list: `ViewerIndices`, worked out with the edit on a page with a hidden layer (no revision, no history: nothing
  there is drawn).
- Serialising runs on the hub's flusher thread, as for the windows' channels, and never waits. A `Memo` shared by
  the viewers' sinks keeps the last batch and its text (`Arc<str>`): viewers that were up to date get equal batches
  one after the other, and the text (the whole page, after a page change) is written once for all of them.

### The paper of a live page (M12, extended by M17)

A live page may have a template, a texture and a background image or page of a PDF: a page of a session seeded from a
note (`live_resume`) has its own, and since M17 the teacher gives any page of the session a template, a texture or an
image from the live window's Page and Fond tabs (`docs/design/paper-projection-narration.md` §1). A browser cannot draw
them, and the hub's events carry no pixels. A page whose paper is **plain** (blank template, no texture, no image: white,
another colour, or slate with the blackboard, which the viewer fills with the paper colour) gets **nothing below**: no key,
no message, no thread (a test checks it). Until M17 this was true of every page of a session that was not resumed; now an
ordinary page with a Seyès template, a texture or an image gets a key and a picture like a resumed sheet, and a white blank
page still costs nothing. The blackboard hides the page's image (Q29): the paper is then the slate with its template and
texture, plain when it has neither.

- **The key** (`paper_key`, `share/live_paper.rs`). `SharedSnapshot` has `paperKey`: 16 hex digits, a digest of the note's
  id, the page size, the paper as drawn (slate while the blackboard is on, like `effectiveBackground`), the template, the
  texture, the image's description (none while the blackboard is on, like `effectiveImage`) and, since M17, the key of the image's pixels (`imagePixels.key`, a digest of the bytes:
  another file under the same name and in the same place is another picture). Absent on plain paper. Next to it,
  `paperImage` (`{ x, y, width, height }` in page units, or absent) is the rectangle where the picture holds an image, and
  nothing more of it: the ink that starts there goes by the tone of that image instead of the paper's (`lib/ink-ground.ts`),
  which Rust works out with the picture and `livePaper` carries (absent when the image does not count, or without one). `SharedPage` has the same for the editor's note. It is opaque and tells nothing of the note; it costs a
  hash per snapshot of such a page.
- **The picture does not travel in the stream.** `livePaper` says only `key`, `version` and `tone`; the viewer fetches the PNG with
  `GET /paper/<key>`. It used to be a data URL in the message, which trapped a slow viewer, measured on 2026-11-04 over
  real TCP with a reader at 300 KB/s and 60 batches a second on a picture of 10 MB (of base64): the viewer was disconnected
  after **15.03 s**, by the limit on the write of one message (the 875 batches queued behind it were still under the 1 024
  of the queue, which would have done the same at 17 s). A reconnection is a new viewer: the picture started from zero,
  for ever. With the sizes under "Cost for a viewer" and base64, that is any viewer under about 530 KB/s (the photo-like
  paper) to 1.25 MB/s (noise), plausible for a class on one Wi-Fi.
- **Who gets what** (`State::served`, `content.rs`). The server holds the current paper's bytes and answers for that key
  alone, by comparing it: no path handling, nothing looked up, no guess reaches anything else. Only the paper of what is
  shown can be fetched (SPEC §4.10: nothing else is reachable): the frozen image's during a pause, a paper made during the
  pause only after the resume, nothing while a note or the waiting screen is shown or on a plain page. Cookie first: `401`
  without it, whatever the key.
- **Limits.** Same slots, same per-address limits, same deadlines for the request as any other request; it is a
  `Phase::Request`, so a slow download makes room by fair share and can keep nobody out. Writing: each 64 KiB within 15 s
  (`Limits::stall`: a client that stopped reading is gone), and the whole within 5 minutes (`Limits::paper_answer`: 10 MB at
  35 KB/s, and a slot never held for ever by a client that reads a trickle). A fixed time for a whole answer (5 s, the
  `RESPONSE_TIMEOUT` of the first version, since given up for every answer) is the wrong measure for it: a viewer at
  600 KB/s needs 17 s. No rate limit: unlike a stream, a fetch copies nothing.
- **`Cache-Control: no-store`**: another picture may come under the same key (below), and a teacher's picture has no reason
  to stay on a pupil's PC or in a proxy. The viewer holds the bytes as long as it needs them.
- **Through a filtering proxy** it is an ordinary complete answer with a length (not a stream, not a `204`): e2guardian may
  hold it until it has read it (see "Through a school's filtering proxy"), and passes it at the end at the latest.
- **`version`.** The key says what the page wants; the file may get other pixels under the same name and place (a
  viewer back from the editor). `version` is a digest of the PNG, so that the message tells a new picture from the one the
  viewer has. A fetch started before a new version is dropped by the viewer, one started after it gets the new bytes.
- **The viewer** (`lib/viewer-paper.ts`, `PaperLoader`). One fetch at a time, with `fetch`, into a blob and a `blob:` URL
  (which the page's `img-src` allows); the paper colour shows meanwhile, and nothing of this touches the stream or the
  sheet. A failure (network, `404`, `503`, a proxy's HTML page) is tried again after 1, 2, 4 and 8 s, then left until the PC
  tells of the paper again; `401` is left to the stream, which brings the code form. Another key or version drops the
  fetch under way and its retries. A fetch still running after 6 minutes (the server gives up after 5: a connection that
  died without a word) is dropped and tried again.
- **Telling.** Each subscription is told after its snapshot and each change while following, even a viewer that has the
  picture: the message is small, and the viewer decides. So a viewer whose fetch failed, or was cut when the teacher left the
  sheet, gets it back with the next snapshot, with no race (the picture is held before the message goes). Only the viewer
  keeps a picture for the way back: on a plain page the server holds none.
- **Showing.** The viewer keeps the last picture apart from the sheet (`ViewerState.livePaper`, which a `live` with `reset`
  does not touch) and draws it (`ViewerState.paper`) only while `live.paperKey` equals its `key`. So a page change shows or
  hides it with the snapshot itself, at once, in whatever order the two arrive, and going to a plain page clears it
  **without any message**. Back on the sheet the viewer still has the picture: nothing is fetched, nothing flashes.
- **Rendering.** What `page.rs` does for the editor's note: `notes::draw_background` at `PAPER_PX` (2 560 px) on the longer side;
  the pixels are the page's own (`PageImage`, `live/paper.rs`: the member written with the page, decoded on demand, the last
  two decoded pictures kept), not the editor's staging area. If the hub's image changed after the snapshot asked for it,
  the picture is skipped and the next snapshot asks again. The two last pictures are
  kept (`LivePapers::pictures`): the sheet and the blackboard over it.
- **Threads.** `ShareSink::send`, on the hub's flusher, calls `LivePapers::saw` for each snapshot in a batch: a comparison
  under a small lock of its own. Only when the paper changed does it start the `share-paper` thread, which ends when
  there is nothing more to do. That thread takes the hub's lock once, to find the file (`LiveHub::page_image`, no pixels
  copied), renders with no lock, and then calls `Share::show_live_paper` (the content's lock, which the flusher never
  takes). A paper overtaken while it was rendering is not sent. A new subscription (`LiveFeed::start`) asks for a pass
  even for the same key: viewers come back from the editor, where the note's file may have got other pixels under the same
  name and place; the pixels' hash finds out (same pixels: the same picture, no render, no message).
- **Memory.** One PNG, as bytes (no base64, no JSON), shared (`Arc<[u8]>`) between the app's two kept pictures and the
  share, and shared by every download. The share lets go of it when the paper changes (a plain page too) and when it stops; a
  download under way ends at the same moment (`Content::served`, a `watch`), so nothing is kept for a slow client. The one
  exception: during a pause in which the paper changed, the frozen image's and the next one, two until the resume. The app's
  two go with the share (`HubFeed` owns `LivePapers`).
- **Pause.** The frozen image keeps the paper of that moment, also for a viewer joining during the pause. A paper that
  comes during the pause is told to nobody and cannot be fetched: it may be a sheet the teacher does not show yet. Known limit:
  a pause pressed in the second it takes to render a new paper freezes that sheet on its paper colour until the resume.
- **What leaves the PC.** `key`, `version` (digests), `tone` (one colour) and the PNG, made from a blank note with the paper and the image only: no
  stroke, hidden or not, can be in it. The real-TCP test looks for the title, tags, layer names, file names, the library and
  the hidden stroke in every message and in the file.
- **Cost for a viewer.** A photo may weigh several MB (synthetic papers at 2 560 × 1 861 through the function then called `background_png`, measured
  2026-11-04: 6.0 MB for a smooth scene with the noise of a sensor, 14.0 MB for pure noise, the worst case; no real
  photo was measured), fetched once, on its own connection: the strokes do not wait for it, and neither do the windows or the other viewers. A
  fork (the sheet changed elsewhere) keeps the id the windows and viewers see (`Page::shown_id`; only the file's real id changes), so the key
  stays the same and the picture is not fetched again.
- **A note's paper still travels in the stream** (`note`, `background`), a data URL, for a viewer already there and one that
  joins. The same fix was not trivially shared (a note has its own diff, its own rendering, and `background` absent means
  "keep"). What is shared is the writing: since a stream's limit counts progress (15 s for each 64 KiB) and no longer the whole
  message, a slow viewer gets through a large note's paper, while the strokes queue behind it up to the 1 024 messages
  of its queue (about 5 minutes at the editor's 3 messages a second). So it can no longer loop at 15 s; it can still be
  behind by the time the picture takes.

### Through a school's filtering proxy (2026-11-03, measured at school)

At school, the viewer's browser reached the share through the school's filtering proxy (e2guardian on the router
`192.168.228.254`, port 3128: the browsers there use it even for local addresses). Joining took 2 minutes, then
everything was instant. The share's journal showed it three times: `POST /join` answered in a few milliseconds, then
`GET /events` arriving 119–120 s later. The cause was the join's answer: a `204` has no length, and some
intermediaries wait for the connection to time out (2 minutes) before passing such an answer on (the same symptom is
described on squid-users, November 2010). Since then the join answers `200 {"joined":true}` with its
`Content-Length`, and `GET /events` follows 70 ms after it through the same proxy. The event stream itself is not
held back by e2guardian: live strokes arrive at once.

The next day the page stayed on its code form with "1 screen connected" on the PC (2026-11-04). e2guardian keeps any
answer to itself until it has read enough of it to scan, whatever its type (`text/event-stream`, `text/plain`,
`application/octet-stream`, `application/json`…): measured through it, a stream was held up to 450 KB and passed from
512 KB, and each message then arrived at once. A note with a large paper had got through the day before; a small page or
the waiting screen never did. So a stream whose request says it came through a proxy (`Via`, `Forwarded`,
`X-Forwarded-For`) starts with 2 MiB of blank SSE comments (a few hundred ms on a LAN, each time it connects). A filter
that adds none of these headers gets no padding: the page then says, after 12 s of "connecting", that a web filter may be
holding the connection. It leaves the code form as soon as the code is accepted: another click would only open one more
stream, counted as one more screen on the PC.

A first guess was wrong and is noted here so that it is not made again: that this PC, closing each connection first,
kept its address pairs reserved for 2 minutes (TIME_WAIT) and that the router's reused ports fell on them. Making the
browser close first changed nothing at school. It stays, as most servers do: after an answer the server waits up to
2 s for the browser to close (browsers close a `Connection: close` connection as soon as they have read the answer),
then closes itself.

Since every browser of the school reaches the share from the proxy's address, the wrong codes and the tokens of a
request through a proxy count for the PC the proxy names, if it names one (2026-11-26: "Access: code, token,
attempts", "Behind a proxy"). Whether this school's e2guardian names the PCs is not known yet: the journal says it.

### Journal

While a share runs, `<library>/_ardoise/diagnostics/share_<local time>.log` gets one line per connection event:
connected (address and port), what was asked (a route of the share, else "(other)"; `/paper/<key>` is named only if the
key is hexadecimal digits, the digest it is meant to be; "through a proxy" when a
`Via`, `Forwarded` or `X-Forwarded-For` header says so, with the PC it names once read as an address and the header
it came from, `(through a proxy, for 192.168.228.37 from X-Forwarded-For)`, or why none counts: `(through a proxy that
names no PC)`, `(through a proxy, no address in X-Forwarded-For)`; the first share at school shows that way what its
proxy really sends, so whether its PCs count apart) and after how long, the status
answered and in how long (for a picture its size too, or why it was not finished), streams opened and closed, connections
refused or closed to make room. Never the code, a cookie, a token, a query string or an unknown path. It comes back to the developer with the library, like the tablet's
diagnostic logs.

### Marks written over the presentation (Q6, decided 2026-11-02)

The viewers show the temporary marks written over the presentation window (M8, `lib/live-marks.ts`), so that the
other screen shows exactly what the projector shows. The presentation window keeps drawing its own marks locally
(no echo, no added latency on the projector) and also reports them:

- `MarksSender` (`lib/live-marks-sender.ts`) calls `live_set_marks(pageIndex, marks)` with the whole list for the
  page, the mark in progress included, reduced to tool, colour, width and rounded points `{x, y, p}`; at most every
  50 ms, one call at a time (order kept); an empty list goes at once; closing the window sends `[]`.
- `LiveSession` keeps the list with the page it belongs to (index, orientation, page size). `set_marks` ignores a
  list for another page (one sent late for the page just left). `sanitize_marks` bounds it (200 marks, 4 000 points
  per mark, 20 000 in all, the first ones kept), drops non-finite points and clamps coordinates, pressure and width.
  A snapshot of another page, orientation or page size clears the marks, as the window does; so do closing the
  presentation window and a new session. Clearing the page, a style or a view change keep them, as in the window.
- `LiveEvent::Marks { marks }` is coalesced like `View` (the latest list wins); a late subscriber gets it after its
  snapshot, and `current_events` includes it, so the frozen image of a pause shows the marks of that moment.
- `feed.rs` writes it from the allow list (`SharedMark`, `SharedMarkPoint`); the viewer's `LiveState.marks` feeds
  `buildScene`, which draws them as the presentation does. The control window stores the event and never draws it.
- Nothing about the marks reaches the note or the library.

### Note of the editor

`share_show({ kind: 'note', note, imageKey })`: the runtime builds `SharedPage` from the editor's note (unsaved state
included) and keeps the previous one: same `id`, page, background, background image and layers, and the old strokes
a prefix of the new ones → `change` = the new strokes; the same paper → `change` = the page without it; otherwise only
`full`. The background and its tone come from `notes::draw_background` (with the staged picture under `imageKey`, like `render_background`) at 2 560 px on the
longer side, **only when it changed** (cached by page size, background and image placement), in `spawn_blocking`;
plain paper (template `blank`, no texture, no image) gives `null`. A paper that could not be made is not kept, above all one
whose image is no longer staged (a note left while the paper of the one before was being rendered): the viewers get the
paper colour, and the next update makes it again. A live page with plain paper (white, another colour,
or slate with the blackboard) is plain too: the viewer draws its paper colour, as the app does before its PNG arrives. A
page with a template, a texture or an image, resumed or not, is not: "The paper of a live page" above.

### Commands (`share.rs`)

| Command | Arguments | Returns |
|---|---|---|
| `share_status` | – (looks at the addresses of the PC again) | `ShareStatus` |
| `share_subscribe` | `onEvent: Channel<ShareStatus>` | current `ShareStatus`; then the status at every change (one subscription per window) |
| `share_start` | – | `ShareStatus` (starts, or returns the running share). Errors `shareNoFreePort`, `sharePortInUse`, `shareUnavailable`, `shareFailed` |
| `share_port` | – | `SharePortSetting` `{ port, sharedPort, own }`: the port this PC asks for, `[share] port`, whether this PC has a port of its own |
| `set_share_port` | `port: number` | `SharePortSetting`; `sharePortInvalid` unless 1024 to 65535 |
| `share_stop` | – | `ShareStatus` (inactive); can be repeated |
| `share_set_paused` | `paused: boolean` | `ShareStatus` |
| `share_show` | `content: ShareContent` | – (ignored while no share runs) |

```ts
type ShareContent = { kind: 'waiting' } | { kind: 'live' } | { kind: 'note'; note: Note; imageKey: string | null };
interface ShareStatus {
  active: boolean;
  port: number;                       // the port listened on; the one this PC asks for when inactive
  requestedPort: number;              // the port asked for at the start; differs from `port` when it was held
  code: string | null;                // "K7M Q2X" while active
  addresses: string[];                // "http://192.168.1.23:8765/", private LAN first; [] when inactive
  qr: { size: number; path: string } | null;   // of addresses[0]
  viewers: number;
  paused: boolean;
  shown: 'waiting' | 'live' | 'note';
}
```

New error codes (`errorCodes.*`): `sharePortInUse`, `shareNoFreePort`, `sharePortInvalid`, `shareUnavailable`,
`shareFailed`. `share_start` while the UI
already said what it shows: the runtime remembers the last `share_show` content even while inactive, and shows it
when the share starts (the UI sends it again after a start anyway).

`RunEvent::Exit` (`lib.rs`) stops the share before the tablet: the port closes and every browser is told `end`.

## Interface

### In the app (main window)

- `lib/share.ts`: the types above and the messages. `lib/api.ts` section "LAN share (M11)": `shareStatus`,
  `shareSubscribe`, `shareStart`, `shareStop`, `shareSetPaused`, `shareShow`; browser stand-in `lib/mock-share.ts`
  (routed by `lib/mock.ts`).
- `lib/share-state.svelte.ts`: one subscription for the app, the status, the panel open or not, and **what is shown**:
  `showLive()`, `showNote(note, imageKey)` (debounced: sent 100 ms after the last change, at most every 300 ms while
  changes keep coming), `showWaiting()`. It always remembers the last content and sends it after `start`.
- Who says what is shown: `LiveView.svelte` (mounted → `showWaiting()`, its session started → `showLive()`),
  `Editor.svelte` (open and every change of the note, from the same `doc` the drafts use → `showNote(...)`),
  `Home.svelte` (library, settings: `showWaiting()` when neither is open). The rule is "what the main window shows"; nothing else is ever shared.
- **The lesson before is never shown.** The hub keeps a stopped session until the next one starts. So the live view says
  « live » only once `live_start` (or `live_resume`) answered: a start that is refused, or waits for the Xiaomi's pages, leaves
  the waiting screen. And `share.rs` shows the waiting screen when it is told « live » while no session runs, whatever the
  interface does; the paper of the live page goes with it. A session that stops while it is
  shown keeps its last page on the screens, one that reconnects included, until the main window shows something else.
- **"Partager sur le réseau"** button (`button[data-action="share"]`) in the live control window's toolbar and in the
  editor's toolbar; it opens the share panel (`.share-panel`), which starts the share.
- **Share panel** (`components/share/SharePanel.svelte`): the address(es) (`[data-share-address]`, the first one
  large, the others below), the QR code (`svg.share-qr`), the code (`[data-share-code]`, large, monospace), the
  number of connected screens (`[data-share-viewers]`, the number as the attribute value), what is shown, **Pause /
  Resume** (`button[data-action="share-pause"]`), **Stop sharing** (`button[data-action="share-stop"]`), a short help
  line (type the address in the other PC's browser, then the code; the firewall prompt: "Réseau privé"), a notice
  when the port asked for was held (`[data-share-port-moved]`, `status.port !== status.requestedPort`: "Port 8765 is
  used by another program: the share uses port 8766, kept for this PC."), errors in words (port in use, no free port:
  the range tried, and the setting to change). A failure is shown as the explanation alone (`sentence()` in `api.ts`:
  a capital and a full stop), without the "Something went wrong." that `genericError` puts before it elsewhere: the
  phrase of the error code already tells what to do.
- **Settings, "Partage sur le réseau"** (`components/SharePortSection.svelte`): "Port du partage", a number field
  (1024 to 65535, validated before saving, with a message in words), saved for this PC through `set_share_port`; says
  that the other computer types the new address, that the firewall permission follows the program (no new prompt),
  and that a running share keeps its port.
- While a share runs, an indicator in the top bar of the library and in the two toolbars
  (`.share-indicator`, with the number of screens) reopens the panel: the teacher always sees that the port is open.
- Texts: `share.*` (panel, buttons) and `errorCodes.share*` in both locales.

### The viewer (other PC, any browser)

- Second Vite entry `app/viewer.html` → `ui/src/viewer/main.ts` → `Viewer.svelte`. **No import of `@tauri-apps/*` nor
  of `lib/api.ts`** (a vitest test checks the module graph). `vite.config.ts`: `build.rolldownOptions.input` (Vite 8's name
  for `rollupOptions`) with both pages, `build.manifest: true`.
- Reuses `lib/live-state.svelte.ts` (`LiveState`: snapshots and batches, exactly as the presentation window),
  `lib/live-render.ts` (`LiveRenderer`, `buildScene`, mode `presentation`: zoom, pan, blackboard, laser dot),
  `lib/live-view.ts` and `lib/ink.ts` (the `ardoise-ink` WebAssembly outlines), so it looks exactly like the app.
  `ViewerCanvas.svelte` is a small canvas component (size, pixel ratio, animation frame, background image from the
  message instead of `render_background`); no marks, no pen: its pointer handling only moves the viewer's own view
  (below).
- A `note` message becomes a `LiveSnapshot` for the same `LiveState` (state `idle`, one page, whole-page view, no
  laser); `noteStrokes` appends; every `note` replaces the strokes (new generation).
- `lib/viewer-stream.ts`: reads `/events` with `fetch` (so that it sees the status: `401` → code form, `503` → "too
  many screens", retried) and a pure SSE parser; reconnects by itself after a cut (0.5 s, 1, 2, 4, then every 5 s),
  shows "reconnecting" meanwhile; after `end` it shows "sharing ended" and keeps trying every 5 s (a new share
  answers `401`: the code form).
- `lib/viewer-state.svelte.ts`: the screen (`code`, `connecting`, `waiting`, `live`, `note`, `ended`), the pause badge,
  the background image (`paper`: the note's, or the live page's when its key matches); pure and tested.
- Before the script runs, `viewer.html` holds a plain message, shown after 15 s: the network is slow (wait, reload), or the
  browser is too old. The page cannot tell which: the policy forbids an inline script.
- Screens: code form (6 characters, autofocus, errors: wrong code with the attempts left, too many attempts with the
  wait), waiting screen, the page full window (black around, like the projector), a full-screen button (Fullscreen
  API; also a double click) that hides with the cursor after 2 s still, "reconnecting" overlay, "sharing ended".
- **The viewer's own view** (Q8, decided 2026-11-03; purely local: nothing is sent, no route, the server stays
  read-only). `lib/viewer-view.ts` (pure, on the geometry of `live-view.ts`) and `lib/viewer-view.svelte.ts`
  (`ViewerView`, owned by `ViewerState` as `view`). The viewer *follows* the PC: it draws `live.view`, the view
  events of the PC. A fit button, the wheel, a drag, a pinch or a key *takes an own view* (`own`): a fit mode
  (`page`: zoom 1; `width`: `fitWidthView`, the top of the page) or a `free` zoom and centre (`LiveViewState`
  vocabulary, zoom 1 to 8, centre clamped by `clampView` so that the page cannot be lost). The view drawn is then
  `resolveView`: the own zoom and centre on the *PC's* blackboard and laser, so that they are always the PC's, and
  `LiveRenderer` draws the page, the marks and the dot in page coordinates at any zoom. `page` and `width` are
  worked out again from the window's size at each frame (a resize or full screen keeps them). While an own view
  is in force, `view` events of the PC change nothing that is drawn; « Follow the PC » (button, or Esc) drops it.
  An action that changes nothing (a drag when the whole page is shown, a zoom out at the limit) does not leave the
  PC's view. A `free` zoom is bound to a page key (`pageKey`: live page index and size, or the note's id) and
  becomes the whole page when the PC shows another page or another note; a fit mode survives page changes, new notes,
  reconnections, pauses and the switch between live and note. The waiting, ended and code screens drop the own
  view. For a note there is no PC view: the default is the whole page and « Follow the PC » is not shown (Esc goes
  back to the whole page).
- Controls: a bar (`role="toolbar"`, `data-action` `fit-page`, `fit-width`, `zoom-out`, `zoom-in`, `follow`,
  and the full-screen button) hidden with the cursor after 2 s like the full-screen button alone was. Mouse: wheel
  zooms around the pointer (like the editor and the live preview), drag moves. Touch: `TouchGestures` of
  `lib/gestures.ts` (one finger moves, two pinch; a double tap is left to full screen). Keys (`liveKeyAction`,
  those of the live windows, minus what changes the PC's page): `0`/`Home`, `W`, `+`/`-`, Shift + arrows, Esc,
  `F`; combinations with Ctrl or Alt are the browser's. The canvas exposes `data-fit` (`follow`, `page`,
  `width`, `free`), `data-zoom` and `data-scale` (CSS pixels per page unit) for the tests.
- Language: French if `navigator.language` starts with `fr`, else English (`resolveLocale('auto', …)`), texts in
  `viewer.*` of the same locale files (parity test).

## Latency (SPEC §4.10: < 150 ms from the stroke drawn to the other screen, on a LAN)

Path: tablet → service → hub (batched every 4 ms) → `ShareSink` (JSON) → viewer queue → socket (`TCP_NODELAY`,
written and flushed per message) → LAN → `fetch` reader → `LiveState` → next animation frame. Measured:

- Crate test: `LiveViewer::send` → bytes read by a TCP client on localhost (median printed, must stay < 20 ms).
- App test: hub input (`LivePoint.recv`) → SSE message read by a TCP client (median printed).
- e2e (Windows, same PC): `recv` of the points → arrival in Node (same wall clock), median < 50 ms asserted; the
  network and the other PC's drawing are what H4 judges by eye (less than 150 ms in total).

## Tests

- `ardoise-share` (Linux, real TCP): wrong / right code, cookie, `401` without it, attempts limit (`429`, then
  allowed again after the window, with an injected clock in the unit tests), 404 for every other path including
  traversal and encoded variants and other methods, snapshot then increments for a late joiner, live batches,
  note full then append, pause (frozen, late joiner during pause, resume), waiting, stop (streams get `end`, port
  refused), slow viewer disconnected without blocking the sender, limits (header size), latency median. Other PCs
  are clients bound to other loopback addresses (`127.0.0.2`…: Windows and Linux route all of `127.0.0.0/8` to
  loopback): hostile PCs holding every shared slot and reconnecting at once while the projector loads the page,
  joins and opens its stream; PCs without the code never taking the reserved slots; the stream rate (`503`, another
  address unaffected, one more after the interval); `421` for foreign `Host` values (no attempt counted); a socket
  with `SO_REUSEADDR` that tries to take the port; a share started again at once on the same port; the port fallback
  (a plain listener on the port asked for, then on the following ones, a range with nothing free, a share started
  on a free port, 65535), the paper of a live page (told after the snapshot, pause, other contents, reconnection) and
  `GET /paper/<key>` (`tests/paper.rs`: cookie, `401` whatever the key, `404` for another key and for every variant of the
  path and method, only the paper of what is shown, a slow download with 60 batches a second going on and the viewer not
  kicked, a client that stops reading, the time limit, a paper that changes during a download, the share stopping during
  one, fair share and the per-address limit, the journal). Behind a proxy (`tests/access.rs`, a loopback address for
  the school's proxy): five wrong codes of one PC do not stop another PC of the same proxy, entries a browser puts
  before the proxy's or a second proxy on the same machine do not change who it is, the ninth token of a PC does not
  push out another PC's, a client
  naming another PC at each try is stopped at its connection's 40, headers that name no PC count for the
  connection, and the journal names the PC. Unit tests for
  the slot choice, the nearby attempts table, the token limit and the stream rate (injected clock), reading
  `X-Forwarded-For` and `Forwarded` (last entry, several lines, two proxies on one machine, ports, IPv6, mapped IPv4,
  malformed, overlong and non-UTF-8 values),
  the per-PC attempts and tokens, the connection's net and the memory bound (100 000 names from one address).
- App (Linux): settings `[share] port` and this machine's `share_port` (order, bad values, atomic write), the fallback
  with a real listener on the port asked for (both ports reported, the port kept for this PC and asked for at the
  next share, nothing written when the port asked for is free), manifest walk (`viewer_assets` with a fake manifest), stripping of live
  batches, note diff (append / full), a share started with a real `LiveHub` and a TCP client receiving live points
  without any path. A resumed sheet with a template, an image and a hidden layer over real TCP (the message, the picture
  fetched and its pixels, `401` and `404`, late joiner, plain page and back, pause, reconnection, blackboard, nothing else of
  the note in any message nor in the file; strokes going on during a download not read); pages with plain paper (no key, no message), and since M17 an ordinary page with a Seyès template, a texture or an image (a key, the picture served, another key for other pixels); `LivePapers` (no work on plain paper, rendered once); ink on the
  paper against the editor's scene, pixel by pixel, with the image's `rect` and `quarter_turns`.
- vitest: SSE parser, stream client (fake `fetch`: 401, 503, reconnect, `end`), viewer state (note → snapshot,
  append, pause, reset, the paper of a live page), the paper's fetch (`viewer-paper.test.ts`: once, retries, a stale key dropped,
  `401`, a fetch that never ends, forgetting), the viewer page drawing that paper, no Tauri import in the viewer, share state (debounce, content after start), panel
  component (address, code, viewers, pause, stop, errors), locales parity.
- e2e (`app/e2e/journeys-m11-share.mjs`, wired in `run.mjs`, `ARDOISE_SHARE_LOOPBACK=1` and a free port in
  `[share]`): live mode with the simulated tablet, share, Node joins with the code and checks the events
  (snapshot, points, latency), 404s, the viewer page and its assets; then a note open in the editor (note message,
  then a change), pause, stop (`end`, port closed). A second journey holds the configured port with a Node `net`
  server on 127.0.0.1 before the share starts: another port with the notice, `GET /` there, `share_port` in this
  PC's table of `ardoise.toml`, the same port without notice at the next share.
- Hardware: H4 in `docs/hardware-tests.md`.

## Decisions made while building M11

Server (package A):

- `on_change` runs on the share's own thread, never on the caller's: calls stay in order, several changes in a
  row are merged into one call with the latest status, and it is never called by nor after `stop()` (the app
  tells its windows itself). `show_waiting` / `show_live` do nothing when already shown; `show_note` nothing for
  a byte-identical `full`.
- Pause on a note or the waiting screen: the viewers get only `pause: true` (they already show that image);
  resume sends the content again only when it changed meanwhile. `freeze()` giving `None` freezes on `waiting`.
- **Stale live subscriptions**: every `LiveFeed::start` gets a subscription of its own; once the share stopped it
  (pause, another content, the viewer left, stop), `LiveViewer::send` on it returns `Err`, so a batch the hub's
  flusher had already taken never reaches a viewer after what replaced live mode (a frozen image that moves, a
  `note` overtaken by an old snapshot).
- Viewer queues: 1 024 messages **and 64 MiB** (one larger message still goes through an empty queue). A full
  queue closes that stream without `end`; the browser reconnects and starts again from a snapshot.
- `PermissionDenied` on bind is also `PortInUse` (Windows answers so for ports reserved by Hyper-V).
- After each non-stream answer, the server does not close first: it reads the client's leftovers (up to 64 KiB)
  until the client closes, for 2 s at most, then closes itself (see "Through a school's filtering proxy" below); a refusal
  such as `431` is thus never destroyed by a reset. A stream also ends when the client sends anything.
- `stop()`: each stream drops its backlog and writes `end` (500 ms at most), connections get 1 s to finish; it
  normally takes well under a millisecond, about 1 s with a viewer that does not read.
- Address probes: 8.8.8.8, then 10.0.0.1, 172.16.0.1, 192.168.0.1, 192.168.1.1 (routing lookups only). Known
  limit: with a VPN that takes the default route, its address may come first (the panel lists every address).
- After the independent review: the per-address limits, no eviction from the attempts table, tokens per address,
  `Content-Type` and `Origin` on `/join`, heads parsed only when complete, the bytes of messages being written
  counted against the queue limit, and at stop a message being written gets 400 ms to finish before `end`.
  `on_change` must not call `stop()`.
- After the second review (findings A–E): the 16 slots reserved for addresses holding a token and the fair-share
  rule above (a few PCs holding every slot with requests they never finish kept the projector out); answers within
  5 s instead of 30 s; the `Host` check (`421`; it replaces "no `Host` check" above); the nearby table of attempts
  and the corrected brute-force figures; the token limit forgetting from the address that holds the most;
  `SO_EXCLUSIVEADDRUSE` on Windows; the stream rate per address.
  - A first version protected requests younger than 2 s from being closed to make room. Dropped: PCs that recycle
    their connections every second keep them all young, and a newcomer then finds nothing to close. Fair share
    needs no age.
  - The real-TCP test with hostile PCs on other loopback addresses found that "the oldest connection that has not
    sent its head" must also follow fair share: a hostile PC reconnecting at once took the slot of the projector's
    connection in the instant between its accept and its request head. It now takes only one of its own address or
    of an address that holds more.
  - The firewall rule follows the program's path: said in the guide and in H4.

App (package B) and review fixes:

- `share_start` never holds the runtime's `running` lock while the server starts (a separate `starting` lock keeps
  two starts from making two servers), so the status callback can always read it.
- Leaving a note (waiting screen, live mode) forgets the note sent: the same note opened again goes whole (it was
  never sent again before, the viewers stayed on the waiting screen).
- `share_stop` forgets the content shown; the window says it again after the next start.
- A port in use is reported with its number (`{detail}`), no free port with the range (`8765-8785`); the port is read
  again at each start, so changing it needs a new share, not a new launch.
- `--self-test` checks that the viewer is embedded (`share:` line; a build without it fails the self-test).
- The editor sends its note without the title (Rust keeps only what is drawn): typing a title sends nothing.

Interfaces (packages C, D):

- The viewer replaces its `LiveState` for each `note` and each `live` batch with `reset: true` (a full redraw even
  for a same-id note); `noteStrokes` go through `receive` as `strokeStart` + `strokeEnd`. After `end` the page stays
  "ended" while the port is closed, and a `401` (a new share) shows the code form. A 45 s silence (the server pings
  every 15 s) aborts and reconnects a half-open stream. A page that comes back on screen, or whose device finds the network
  again (`visibilitychange`, `pageshow`, `online`), reconnects at once when its stream gave nothing for 20 s, a ping missed: a
  phone's timers may sleep with it, and the page would show an old sheet with no sign of it. The SSE parser searches each character once (a message of
  megabytes in small chunks). An opening stream clears the pause badge.
- The share panel is a modal of `Home.svelte`, over the library, the editor and live mode; while it is open the
  editor's and the live window's shortcuts (and cut / paste) are off, Esc closes the panel only; closing it never
  stops the share. Notes are sent 100 ms after the last change, at most every 300 ms.

## Work packages

| Package | Profile | Owns |
|---|---|---|
| A — server crate | specialiste | `crates/ardoise-share/**` |
| B — app integration | specialiste | `crates/ardoise-core/src/settings.rs` (`ShareSettings`), `app/src-tauri/src/share.rs` (+ `share/`), `app/src-tauri/src/lib.rs`, `app/src-tauri/src/live.rs`, `app/src-tauri/src/live/hub.rs` (`current_events`, `Arc`), `app/src-tauri/Cargo.toml` |
| C — viewer | developpeur | `app/viewer.html`, `app/vite.config.ts`, `app/ui/src/viewer/**`, `lib/viewer-*.ts` (+ tests), locales section `viewer` |
| D — share in the app's interface | developpeur | `lib/api.ts` (share section), `lib/mock-share.ts`, `lib/mock.ts`, `lib/share-state.svelte.ts`, `components/share/**`, hooks in `LiveView.svelte`, `Editor.svelte`, `Home.svelte`, locales section `share` and `errorCodes.share*` |
| E — e2e, guide, H4 | developpeur | `app/e2e/journeys-m11-share.mjs`, `app/e2e/run.mjs`, `docs/guide/guide.fr.md`, `docs/guide/guide.en.md`, `docs/hardware-tests.md` |

Contracts (this document, `crates/ardoise-share/src/lib.rs` signatures, `app/ui/src/lib/share.ts`) are set in the
contracts commit; a package that needs to change one says so in its report.
