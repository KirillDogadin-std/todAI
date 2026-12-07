// The flow overlay: the session's activities as a tree, and the selected
// one's details (beside it on a wide screen, below it on a phone). Opened
// with `f` or the Flow button on a board. Board text only ever reaches the
// page through textContent and renderMarkdown.

import { renderMarkdown, plainText } from "./markdown.js";

const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
};
const button = (label, onClick, cls) => {
  const b = el("button", cls, label);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
};

const MARK = { active: "●", parked: "◐", done: "✓", dropped: "✗" };

// The tree as rows, depth first, children in the order they were added;
// folded nodes' children are left out. Mirrors todai_core::flow::rows.
export function rows(nodes, collapsed) {
  const kids = new Map();
  for (const n of nodes) {
    const k = n.parent ?? "";
    if (!kids.has(k)) kids.set(k, []);
    kids.get(k).push(n);
  }
  const parkedBelow = (id) =>
    (kids.get(id) || []).reduce((s, k) => s + (k.status === "parked" ? 1 : 0) + parkedBelow(k.id), 0);
  const out = [];
  const walk = (n, depth, rails, last) => {
    let prefix = "";
    if (depth > 0) prefix = rails.map((r) => (r ? "│  " : "   ")).join("") + (last ? "└─ " : "├─ ");
    const children = kids.get(n.id) || [];
    out.push({ node: n, prefix, kids: children.length, parkedBelow: parkedBelow(n.id) });
    if (collapsed.has(n.id)) return;
    const next = depth > 0 ? [...rails, !last] : rails;
    children.forEach((k, i) => walk(k, depth + 1, next, i === children.length - 1));
  };
  const roots = kids.get("") || [];
  roots.forEach((r, i) => walk(r, 0, [], i === roots.length - 1));
  return out;
}

export class Flow {
  // `hooks`: load() -> FlowView, board() -> BoardView (for link titles),
  // setStatus(id, status), openItem(id).
  constructor(hooks) {
    this.hooks = hooks;
    this.view = null;
    this.cursor = null;
    this.collapsed = new Set();
    this.box = null;
  }

  get open() {
    return !!this.box && !this.box.hidden;
  }

  async toggle(show) {
    if (show ?? !this.open) {
      this.ensureBox();
      this.box.hidden = false;
      await this.refresh();
      if (!this.cursor || !this.node(this.cursor)) this.select(this.view.current ?? this.view.nodes[0]?.id);
      this.draw();
    } else if (this.box) {
      this.box.hidden = true;
    }
  }

  async refresh() {
    if (!this.open) return;
    this.view = await this.hooks.load();
    this.draw();
  }

  node(id) {
    return this.view?.nodes.find((n) => n.id === id);
  }

  path(id) {
    const p = [];
    for (let n = this.node(id); n; n = n.parent ? this.node(n.parent) : null) p.push(n);
    return p;
  }

  select(id) {
    if (!id) return;
    for (const a of this.path(id).slice(1)) this.collapsed.delete(a.id);
    this.cursor = id;
  }

  ensureBox() {
    if (this.box) return;
    const box = el("div", "flow");
    box.id = "flow";
    box.hidden = true;
    const panel = el("div", "flow-panel");
    const head = el("div", "flow-head");
    this.title = el("h2", null, "Flow");
    this.count = el("span", "count");
    head.append(this.title, this.count, button("×", () => this.toggle(false), "small close"));
    this.tree = el("ul", "flow-tree");
    this.detail = el("div", "flow-detail");
    const body = el("div", "flow-body");
    body.append(this.tree, this.detail);
    panel.append(head, body, el("p", "hint flow-keys", "j k move · h l fold · 1–9 open link · a p x X switch, park, done, drop · c now · Esc close"));
    box.append(panel);
    // A click on the backdrop closes it.
    box.addEventListener("click", (e) => e.target === box && this.toggle(false));
    document.body.append(box);
    this.box = box;
  }

  draw() {
    if (!this.open || !this.view) return;
    const v = this.view;
    const parked = v.nodes.filter((n) => n.status === "parked").length;
    this.count.textContent = `${v.nodes.length} activities${parked ? ` · ${parked} parked` : ""}`;
    const rs = rows(v.nodes, this.collapsed);
    this.tree.replaceChildren();
    if (!rs.length) {
      this.tree.append(el("li", "empty", "No flow yet. The agent adds a node (todai flow add) each time you choose what to work on."));
      this.detail.replaceChildren();
      return;
    }
    for (const r of rs) {
      const n = r.node;
      const li = el("li", "flow-row" + (n.id === this.cursor ? " current" : ""));
      li.dataset.id = n.id;
      li.append(el("span", "flow-prefix", r.prefix));
      const folded = this.collapsed.has(n.id) && r.kids > 0;
      li.append(el("span", `flow-mark ${n.status}`, MARK[n.status] ?? "?"));
      li.append(el("span", "id", n.id));
      li.append(el("span", `flow-title ${n.status}${n.id === v.current ? " now" : ""}`, n.title));
      const badges = [];
      if (n.id === v.current) badges.push("now");
      if (folded) badges.push(`+${r.kids}${r.parkedBelow ? ` · ${r.parkedBelow} parked` : ""}`);
      if (badges.length) li.append(el("span", "flow-badge" + (folded && r.parkedBelow ? " parked" : ""), badges.join(" ")));
      li.addEventListener("click", () => {
        if (this.cursor === n.id && r.kids) this.toggleFold(n.id);
        this.select(n.id);
        this.draw();
      });
      this.tree.append(li);
    }
    this.tree.querySelector(".current")?.scrollIntoView({ block: "nearest" });
    this.drawDetail();
  }

  drawDetail() {
    const n = this.node(this.cursor);
    this.detail.replaceChildren();
    if (!n) return;
    const crumbs = this.path(n.id).slice(1).reverse().map((p) => p.title);
    if (crumbs.length) this.detail.append(el("p", "hint", crumbs.join(" › ")));
    this.detail.append(el("h3", "flow-heading", n.title));
    const by = n.status_by === "operator" ? "you" : "agent";
    const st = el("p", "flow-status");
    st.append(el("span", `flow-mark ${n.status}`, `${MARK[n.status]} ${n.status}`), el("span", "muted", ` · set by ${by} · ${n.id}`));
    if (n.status_note) st.append(el("span", "note", ` · ${n.status_note}`));
    this.detail.append(st);
    const acts = el("div", "row");
    for (const [s, label] of [["active", "Switch to"], ["parked", "Park"], ["done", "Done"], ["dropped", "Drop"]]) {
      const b = button(label, () => this.hooks.setStatus(n.id, s), "small");
      b.disabled = n.status === s;
      acts.append(b);
    }
    this.detail.append(acts);
    const sum = el("div", "md flow-summary");
    if (n.summary) sum.append(renderMarkdown(n.summary));
    else sum.append(el("p", "muted", "No summary."));
    this.detail.append(sum);
    if (n.links.length) {
      const board = this.hooks.board();
      const items = new Map([...(board?.decisions ?? []), ...(board?.todos ?? [])].map((i) => [i.id, i]));
      this.detail.append(el("h2", "flow-sub", "On the board"));
      const ul = el("ul", "flow-links");
      n.links.forEach((id, i) => {
        const li = el("li");
        li.append(el("span", "id", i < 9 ? `${i + 1}` : ""));
        const item = items.get(id);
        if (!item) {
          li.append(el("span", "muted", `${id} (removed from the board)`));
        } else {
          const a = el("a", null, `${id}  ${plainText(item.title).trim()}`);
          a.href = "#";
          a.addEventListener("click", (e) => {
            e.preventDefault();
            this.openLink(id);
          });
          const state = item.status === "resolved" ? `→ ${item.resolution}` : item.status ?? (item.done ? "done" : "pending");
          li.append(a, el("span", "muted", ` ${state}`));
        }
        ul.append(li);
      });
      this.detail.append(ul);
    }
    if (n.pointers.length) {
      this.detail.append(el("h2", "flow-sub", "Pointers"));
      const ul = el("ul", "flow-links");
      for (const p of n.pointers) {
        const li = el("li");
        li.append(el("code", null, p));
        ul.append(li);
      }
      this.detail.append(ul);
    }
  }

  toggleFold(id) {
    if (!this.collapsed.delete(id)) this.collapsed.add(id);
  }

  openLink(id) {
    this.toggle(false);
    this.hooks.openItem(id);
  }

  step(d) {
    const rs = rows(this.view.nodes, this.collapsed);
    if (!rs.length) return;
    const i = rs.findIndex((r) => r.node.id === this.cursor);
    const j = i < 0 ? 0 : Math.max(0, Math.min(rs.length - 1, i + d));
    this.select(rs[j].node.id);
  }

  // Keys while open; returns whether the key was used (all are).
  key(e) {
    const k = e.key;
    const n = this.node(this.cursor);
    const kids = n ? this.view.nodes.filter((c) => c.parent === n.id) : [];
    if (k === "Escape" || k === "q" || k === "f") return this.toggle(false), true;
    if (k === "j" || k === "ArrowDown") this.step(1);
    else if (k === "k" || k === "ArrowUp") this.step(-1);
    else if (k === "g" || k === "Home") this.step(-1e9);
    else if (k === "G" || k === "End") this.step(1e9);
    else if ((k === "h" || k === "ArrowLeft") && n) {
      if (kids.length && !this.collapsed.has(n.id)) this.collapsed.add(n.id);
      else if (n.parent) this.select(n.parent);
    } else if ((k === "l" || k === "ArrowRight") && n) {
      if (!this.collapsed.delete(n.id) && kids.length) this.select(kids[0].id);
    } else if ((k === "Enter" || k === "o" || k === " ") && n) this.toggleFold(n.id);
    else if (k === "c" && this.view.current) this.select(this.view.current);
    else if (/^[1-9]$/.test(k) && n) {
      const id = n.links[Number(k) - 1];
      if (id) this.openLink(id);
      return true;
    } else if ("apxX".includes(k) && k.length === 1 && n) {
      const s = { a: "active", p: "parked", x: "done", X: "dropped" }[k];
      if (n.status !== s) this.hooks.setStatus(n.id, s);
    } else return true;
    e.preventDefault();
    this.draw();
    return true;
  }
}
