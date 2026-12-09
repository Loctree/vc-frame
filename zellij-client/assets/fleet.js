/**
 * Authenticated Fleet & Centrala Control Panel client module (/fleet)
 * Zero external dependencies, strict CSP default-src 'self' compliant.
 */

const baseUrl = document.body.dataset.baseUrl || "/";
const initialAuth = document.body.dataset.authenticated === "true";

const authBadge = document.getElementById("auth-mode-badge");
const topControls = document.getElementById("top-controls");
const loginGate = document.getElementById("login-gate");
const fleetMain = document.getElementById("fleet-main");
const loginForm = document.getElementById("fleet-login-form");
const loginError = document.getElementById("fleet-login-error");
const filterInput = document.getElementById("fleet-filter");
const togglePollBtn = document.getElementById("toggle-poll-btn");
const refreshBtn = document.getElementById("refresh-btn");

let latestData = null;
let autoPoll = true;
let pollTimer = null;

function el(tag, props = {}, children = []) {
    const node = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
        if (v === null || v === undefined) continue;
        if (k === "className") node.className = v;
        else if (k === "text") node.textContent = String(v);
        else if (k === "href") node.setAttribute("href", String(v));
        else if (k === "target") node.setAttribute("target", String(v));
        else if (k === "rel") node.setAttribute("rel", String(v));
        else node.setAttribute(k, String(v));
    }
    for (const child of children) {
        if (child === null || child === undefined) continue;
        if (typeof child === "string") {
            node.appendChild(document.createTextNode(child));
        } else {
            node.appendChild(child);
        }
    }
    return node;
}

function showLoginGate(message = "") {
    topControls.classList.add("hidden");
    fleetMain.classList.add("hidden");
    loginGate.classList.remove("hidden");
    authBadge.className = "badge amber";
    authBadge.textContent = "LOCKED (401)";
    loginError.textContent = message;
}

function showDashboard(readOnly) {
    loginGate.classList.add("hidden");
    topControls.classList.remove("hidden");
    fleetMain.classList.remove("hidden");
    if (readOnly) {
        authBadge.className = "badge amber";
        authBadge.textContent = "AUTHENTICATED · READ-ONLY";
    } else {
        authBadge.className = "badge green";
        authBadge.textContent = "AUTHENTICATED · FULL";
    }
}

async function fetchStatus() {
    try {
        const res = await fetch(`${baseUrl}api/fleet/status`, {
            method: "GET",
            credentials: "include",
            headers: { Accept: "application/json" },
        });
        if (res.status === 401) {
            showLoginGate("Session expired or unauthorized.");
            return;
        }
        if (!res.ok) {
            return;
        }
        latestData = await res.json();
        showDashboard(Boolean(latestData.read_only));
        renderAll();
    } catch (_err) {
        // Keep last rendered state on transient network jitter
    }
}

function matchesQuery(haystack, query) {
    if (!query) return true;
    return haystack.toLowerCase().includes(query);
}

function renderAll() {
    if (!latestData) return;
    const query = (filterInput?.value || "").trim().toLowerCase();

    const totals = latestData.vc_frame?.totals || {};
    const cp = latestData.control_plane || {};
    const centralaWrap = latestData.centrala || {};
    const centrala = centralaWrap.snapshot || null;

    document.getElementById("kpi-sessions").textContent = `${totals.sessions_live ?? 0} live`;
    document.getElementById("kpi-sessions-sub").textContent =
        `${totals.sessions_exited ?? 0} exited · ${totals.clients_total ?? 0} viewer(s)`;

    document.getElementById("kpi-agents").textContent =
        `${totals.agents_alive ?? 0} / ${totals.agents_total ?? 0}`;
    document.getElementById("kpi-agents-sub").textContent =
        `${totals.agents_dead ?? 0} dead or exited in panes`;

    if (cp.available) {
        document.getElementById("kpi-cp").textContent = `${cp.active_runs_count ?? 0} active`;
        document.getElementById("kpi-cp-sub").textContent =
            `${cp.stalled_runs_count ?? 0} stalled · ${cp.recent_runs_count ?? 0} recent`;
    } else {
        document.getElementById("kpi-cp").textContent = "offline";
        document.getElementById("kpi-cp-sub").textContent = cp.server_url || "127.0.0.1:3024";
    }

    if (centrala && centrala.counts) {
        const c = centrala.counts;
        document.getElementById("kpi-centrala").textContent = `${c.needs_ack ?? 0} needs-ack`;
        document.getElementById("kpi-centrala-sub").textContent =
            `${c.tasks_free ?? 0} free tasks · ${c.cards_open ?? 0} open cards`;
    } else {
        document.getElementById("kpi-centrala").textContent = "no snapshot";
        document.getElementById("kpi-centrala-sub").textContent = "awaiting centrala-fleet-bridge";
    }

    const ts = latestData.generated_at_unix
        ? new Date(latestData.generated_at_unix * 1000).toLocaleTimeString()
        : "";
    document.getElementById("last-updated").textContent = ts ? `Updated ${ts}` : "";

    renderSessions(latestData.vc_frame?.sessions || [], query);
    renderX9Bus(latestData.x9bus?.channels || [], cp, latestData.vc_frame?.sessions || [], query);
    renderCentrala(centralaWrap, query);
}

function renderSessions(sessions, query) {
    const grid = document.getElementById("sessions-grid");
    grid.replaceChildren();

    const filtered = sessions.filter((s) => {
        const agentBlob = (s.agents || [])
            .map((a) => `${a.x9bus_name || ""} ${a.provider || ""} ${a.title || ""}`)
            .join(" ");
        return matchesQuery(`${s.name} ${agentBlob}`, query);
    });

    if (filtered.length === 0) {
        grid.appendChild(
            el("div", {
                className: "card muted",
                text: "No vc-frame sessions match the current filter.",
            })
        );
        return;
    }

    for (const s of filtered) {
        const stateBadge = s.is_dead
            ? el("span", { className: "badge red", text: "EXITED" })
            : el("span", { className: "badge green", text: "LIVE" });

        const head = el("div", { className: "card-head" }, [
            el("span", { className: "card-title", text: s.name }),
            stateBadge,
        ]);

        const chips = el("div", { className: "chips" });
        if ((s.agents || []).length > 0) {
            for (const a of s.agents) {
                const chPrefix = a.x9bus_channel ? `ch${a.x9bus_channel} · ` : "";
                const label = `${chPrefix}${a.x9bus_name || a.title || a.provider || "agent"} (${a.provider || "?"})`;
                chips.appendChild(
                    el("span", {
                        className: a.alive ? "badge accent" : "badge amber",
                        text: a.alive ? label : `${label} · exited`,
                    })
                );
            }
        } else {
            chips.appendChild(
                el("span", {
                    className: "badge",
                    text: s.is_dead ? "resurrectable layout" : `${s.terminal_panes || 0} terminal pane(s)`,
                })
            );
        }

        const clientsCount = (s.connected_clients || 0) + (s.web_clients || 0);
        const meta = el("div", { className: "meta-row" }, [
            el("span", {
                text: `${s.agents_alive || 0}/${s.agents_total || 0} agents alive · ${clientsCount} viewer(s)`,
            }),
            el("span", { text: s.age_compact || "" }),
        ]);

        const openLink = el("a", {
            className: "btn primary",
            href: `${baseUrl}${encodeURIComponent(s.name)}`,
            text: s.is_dead ? "Resurrect in Web Terminal ↗" : "Open Web Terminal ↗",
        });

        grid.appendChild(el("div", { className: "card" }, [head, chips, meta, openLink]));
    }
}

function renderX9Bus(channels, cp, sessions, query) {
    const tbody = document.getElementById("x9bus-tbody");
    tbody.replaceChildren();

    const cpBySid = new Map();
    for (const run of cp.active_runs || []) {
        if (run.agent_session_id) cpBySid.set(run.agent_session_id, run);
    }

    const livePaneSids = new Set();
    for (const s of sessions) {
        if (s.is_dead) continue;
        for (const a of s.agents || []) {
            if (a.alive && a.provider_session_id) livePaneSids.add(a.provider_session_id);
        }
    }

    const sorted = [...channels].sort((a, b) => Number(a.channel) - Number(b.channel));
    for (const ch of sorted) {
        const blob = `ch${ch.channel} ${ch.display_name} ${ch.provider || ""} ${ch.frame_session || ""} ${ch.workspace || ""}`;
        if (!matchesQuery(blob, query)) continue;

        const sid = ch.provider_session_id || "";
        const hasPane = sid && livePaneSids.has(sid);
        const cpRun = sid ? cpBySid.get(sid) : null;
        const workerAlive = Boolean(hasPane || (cpRun && cpRun.worker_alive));

        let statusBadge;
        if (workerAlive && ch.follower_alive) {
            statusBadge = el("span", { className: "badge green", text: "LIVE + BUS" });
        } else if (workerAlive) {
            statusBadge = el("span", { className: "badge accent", text: "LIVE (no follower)" });
        } else if (ch.follower_alive) {
            statusBadge = el("span", { className: "badge amber", text: "ORPHAN FOLLOWER" });
        } else {
            statusBadge = el("span", { className: "badge red", text: "OFFLINE" });
        }

        const sessionCell = ch.frame_session
            ? el("a", {
                  className: "mono",
                  style: "color:var(--accent);",
                  href: `${baseUrl}${encodeURIComponent(ch.frame_session)}`,
                  text: ch.frame_session,
              })
            : el("span", { className: "muted", text: "—" });

        const provModel = [ch.provider, ch.model].filter(Boolean).join(" · ") || "—";
        const shortWorkspace = ch.workspace
            ? ch.workspace.split("/").slice(-2).join("/")
            : "—";

        tbody.appendChild(
            el("tr", {}, [
                el("td", { className: "mono", text: `ch${ch.channel}` }),
                el("td", { text: ch.display_name }),
                el("td", { className: "mono muted", text: provModel }),
                el("td", {}, [statusBadge]),
                el("td", {}, [sessionCell]),
                el("td", { className: "mono muted", text: shortWorkspace }),
                el("td", { className: "mono muted", text: sid ? sid.slice(0, 13) + "…" : "—" }),
            ])
        );
    }
}

function renderCentrala(centralaWrap, query) {
    const container = document.getElementById("centrala-panel");
    const originSlot = document.getElementById("centrala-origin-slot");
    container.replaceChildren();
    originSlot.replaceChildren();

    const snap = centralaWrap.snapshot;
    if (!centralaWrap.available || !snap) {
        container.appendChild(
            el("div", { className: "card muted" }, [
                el("div", {
                    text: `Centrala snapshot not present yet at ${centralaWrap.snapshot_path || "~/.vibecrafted/control_plane/centrala-fleet-snapshot.json"}.`,
                }),
                el("div", {
                    className: "mono",
                    style: "font-size:0.8rem;",
                    text: "Run ~/.vibecrafted/bridges/centrala/centrala-fleet-bridge.mjs --write-default-snapshot or set VC_CENTRALA_SNAPSHOT_PATH.",
                }),
            ])
        );
        return;
    }

    if (snap.board_origin && /^https?:\/\//i.test(String(snap.board_origin))) {
        originSlot.appendChild(
            el("a", {
                href: String(snap.board_origin),
                target: "_blank",
                rel: "noopener noreferrer",
                style: "color:var(--accent);",
                text: `${snap.board_origin} ↗`,
            })
        );
    }

    const needsAck = (snap.needs_ack || []).filter((c) =>
        matchesQuery(`${c.id || ""} ${c.project || ""} ${c.title || ""}`, query)
    );
    const freeTasks = (snap.tasks_free || []).filter((t) =>
        matchesQuery(`${t.id || ""} ${t.project || ""} ${t.title || ""}`, query)
    );
    const agents = (snap.agents || []).filter((a) =>
        matchesQuery(`${a.agent || ""} ${a.machine || ""} ${a.plane || ""}`, query)
    );

    const grid = el("div", { className: "sessions-grid", style: "margin-bottom:14px;" });

    const ackCard = el("div", { className: "card" }, [
        el("div", { className: "card-head" }, [
            el("span", { className: "card-title", text: "Cards Needing Agent ACK" }),
            el("span", { className: "badge amber", text: String(needsAck.length) }),
        ]),
    ]);
    if (needsAck.length === 0) {
        ackCard.appendChild(el("div", { className: "muted", text: "All answered cards acknowledged." }));
    } else {
        for (const item of needsAck.slice(0, 6)) {
            ackCard.appendChild(
                el("div", {
                    className: "mono",
                    style: "font-size:0.8rem;",
                    text: `[${item.project || "board"}] ${item.id}: ${item.title || ""} (${item.plane || "local"})`,
                })
            );
        }
    }
    grid.appendChild(ackCard);

    const taskCard = el("div", { className: "card" }, [
        el("div", { className: "card-head" }, [
            el("span", { className: "card-title", text: "Free Board Tasks" }),
            el("span", { className: "badge accent", text: String(freeTasks.length) }),
        ]),
    ]);
    if (freeTasks.length === 0) {
        taskCard.appendChild(el("div", { className: "muted", text: "No unassigned tasks waiting." }));
    } else {
        for (const t of freeTasks.slice(0, 6)) {
            taskCard.appendChild(
                el("div", {
                    className: "mono",
                    style: "font-size:0.8rem;",
                    text: `[${t.priority || "P2"}] ${t.id}: ${t.title || ""}`,
                })
            );
        }
    }
    grid.appendChild(taskCard);
    container.appendChild(grid);

    if (agents.length > 0) {
        const tbody = el("tbody");
        for (const a of agents) {
            const planeBadge =
                a.plane === "cloud-mcp"
                    ? el("span", { className: "badge purple", text: "cloud-mcp" })
                    : el("span", { className: "badge green", text: a.plane || "local-tailnet" });
            tbody.appendChild(
                el("tr", {}, [
                    el("td", { className: "mono", text: a.agent || "—" }),
                    el("td", {}, [planeBadge]),
                    el("td", { className: "mono muted", text: a.machine || "—" }),
                    el("td", { className: "mono", text: String(a.open_cards_authored ?? 0) }),
                    el("td", { className: "mono", text: String(a.needs_ack_cards ?? 0) }),
                    el("td", { className: "mono", text: String(a.held_tasks ?? 0) }),
                    el("td", { className: "mono muted", text: a.last_seen_at || "—" }),
                ])
            );
        }
        container.appendChild(
            el("div", { className: "table-wrap" }, [
                el("table", {}, [
                    el("thead", {}, [
                        el("tr", {}, [
                            el("th", { text: "Author / Agent" }),
                            el("th", { text: "Plane" }),
                            el("th", { text: "Machine" }),
                            el("th", { text: "Open Cards" }),
                            el("th", { text: "Needs ACK" }),
                            el("th", { text: "Held Tasks" }),
                            el("th", { text: "Last Seen" }),
                        ]),
                    ]),
                    tbody,
                ]),
            ])
        );
    }
}

loginForm?.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    loginError.textContent = "";
    const token = document.getElementById("fleet-token-input").value.trim();
    const remember = document.getElementById("fleet-remember-input").checked;
    if (!token) return;

    try {
        const res = await fetch(`${baseUrl}command/login`, {
            method: "POST",
            credentials: "include",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ auth_token: token, remember_me: remember }),
        });
        if (!res.ok) {
            loginError.textContent = "Invalid or revoked vc-frame web authentication token.";
            return;
        }
        document.getElementById("fleet-token-input").value = "";
        await fetchStatus();
        startPolling();
    } catch (_e) {
        loginError.textContent = "Failed to reach vc-frame web server.";
    }
});

filterInput?.addEventListener("input", () => renderAll());
refreshBtn?.addEventListener("click", () => fetchStatus());
togglePollBtn?.addEventListener("click", () => {
    autoPoll = !autoPoll;
    togglePollBtn.textContent = `Auto 5s: ${autoPoll ? "ON" : "OFF"}`;
    if (autoPoll) startPolling();
    else if (pollTimer) clearInterval(pollTimer);
});

function startPolling() {
    if (pollTimer) clearInterval(pollTimer);
    if (!autoPoll) return;
    pollTimer = setInterval(() => {
        if (!document.hidden) fetchStatus();
    }, 5000);
}

if (initialAuth) {
    showDashboard(document.body.dataset.readOnly === "true");
    fetchStatus();
    startPolling();
} else {
    showLoginGate();
}
