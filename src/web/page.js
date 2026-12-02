// The status page's script: it swaps in each body the stream sends, writes
// each time in the reader's own time zone, and marks the page stale while the
// stream is down. The browser reconnects by itself after an error; a stream
// that goes silent without one (a laptop asleep, a dropped network) is found
// by the keepalive the server sends between pages: when none comes in time,
// the page is marked stale and the stream opened again.
const page = document.getElementById("page");
const live = document.getElementById("live");
const mark = (word, cls) => { live.textContent = word; live.className = cls; };
const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n) => String(n).padStart(2, "0");
const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
const local = () => {
  const now = new Date();
  for (const t of page.querySelectorAll("time[datetime]")) {
    const d = new Date(t.getAttribute("datetime"));
    if (Number.isNaN(d.getTime())) continue;
    const days = Math.round((midnight(now) - midnight(d)) / 86400000);
    const day = days === 0 ? "today" : days === 1 ? "yesterday"
      : `${d.getDate()} ${months[d.getMonth()]}${d.getFullYear() === now.getFullYear() ? "" : ` ${d.getFullYear()}`}`;
    if (t.dataset.show === "ago") {
      t.textContent = days <= 1 ? day : `${days} days ago`;
    } else {
      t.textContent = `${day} ${two(d.getHours())}:${two(d.getMinutes())}`;
    }
    t.title = d.toString();
  }
};
local();
// The server says how often it sends a keepalive; until it has, its default.
let every = 15000;
let events;
let watchdog;
const heard = () => {
  clearTimeout(watchdog);
  watchdog = setTimeout(() => { mark("stale: reconnecting", "stale"); follow(); }, every * 2.5);
};
const follow = () => {
  if (events) events.close();
  events = new EventSource("/events");
  // mike-keep: ts-html-sink the stream sends only the body src/web/page.rs makes, where every text is escaped and every link is http or https (tests/web.rs checks hostile titles)
  events.addEventListener("page", (e) => { page.innerHTML = e.data; local(); mark("live", "live"); heard(); });
  events.addEventListener("alive", (e) => {
    const ms = Number(e.data);
    if (ms > 0) every = ms;
    mark("live", "live");
    heard();
  });
  events.addEventListener("open", () => { mark("live", "live"); heard(); });
  events.addEventListener("error", () => mark("stale: reconnecting", "stale"));
  heard();
};
follow();
