//! Contextual help overlay for the active tab.

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Padding, Paragraph, Wrap},
};

use crate::ui::{
    ClickableRegions, Component, ComponentContext, Effect, HandlerContext, HostView, Lang,
    TAB_COUNT, UiState, fade_scroll_edges, panel_block, pick, tab_titles, theme,
    try_handle_pane_scroll, try_handle_pane_wheel, widgets::scrollbar::draw_scrollbar,
};

// Compile-time tripwire: adding a tab must also add a `HelpContext`
// variant, `from_state` arm, and key tables, or the new tab would
// silently render another view's help.
const _: () = assert!(TAB_COUNT == 5, "update HelpContext for the new tab");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HelpContext {
    Overview,
    Details,
    Activity,
    Graph,
    HostSockets,
    Health,
    HostInterfaces,
    HostDns,
}

impl HelpContext {
    fn from_state(ui_state: &UiState) -> Self {
        match ui_state.selected_tab {
            0 => Self::Overview,
            1 => Self::Details,
            2 => Self::Activity,
            3 => Self::Graph,
            4 => match ui_state.host_view {
                HostView::Findings => Self::Health,
                HostView::Sockets => Self::HostSockets,
                HostView::Interfaces => Self::HostInterfaces,
                HostView::Dns => Self::HostDns,
            },
            // `selected_tab` is always < TAB_COUNT (jump_to_tab / next_tab
            // enforce it); the tripwire above keeps this match exhaustive.
            _ => Self::Overview,
        }
    }

    fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Overview => tab_titles(lang)[0],
            Self::Details => tab_titles(lang)[1],
            Self::Activity => tab_titles(lang)[2],
            Self::Graph => tab_titles(lang)[3],
            Self::HostSockets => pick(lang, "Health & Host · Sockets", "健康与主机 · 套接字"),
            Self::Health => pick(lang, "Health & Host · Findings", "健康与主机 · 发现"),
            Self::HostInterfaces => pick(lang, "Health & Host · Interfaces", "健康与主机 · 接口"),
            Self::HostDns => pick(
                lang,
                "Health & Host · DNS resolvers",
                "健康与主机 · DNS 解析器",
            ),
        }
    }

    fn introduction(self, lang: Lang) -> &'static [&'static str] {
        match (self, lang) {
            (Self::Overview, Lang::En) => &[
                "Overview is the connection browser for traffic RustNet has captured.",
                "Find connections by process, address, or protocol, then open one in Details.",
            ],
            (Self::Overview, Lang::Zh) => &[
                "总览是浏览 RustNet 所捕获流量的连接浏览器。",
                "按进程、地址或协议查找连接，然后在详情中打开其中一个。",
            ],
            (Self::Details, Lang::En) => &[
                "Details explains the selected connection using captured traffic and metadata.",
                "Inspect its endpoints, process, protocol, timing, and transport health.",
            ],
            (Self::Details, Lang::Zh) => &[
                "详情使用捕获的流量与元数据解释所选连接。",
                "查看其端点、进程、协议、计时与传输健康。",
            ],
            (Self::Activity, Lang::En) => &[
                "Activity compares captured traffic by application and process.",
                "Spot heavy senders or receivers, inspect PIDs and peers, and check capture coverage.",
                "Egress (TX) is outgoing traffic; ingress (RX) is incoming traffic to this device.",
            ],
            (Self::Activity, Lang::Zh) => &[
                "活动按应用与进程比较已捕获流量。",
                "找出流量最大的发送方或接收方，查看 PID 与对端，并检查捕获覆盖。",
                "出站 (TX) 是发往外部的流量；入站 (RX) 是流入本设备的流量。",
            ],
            (Self::Graph, Lang::En) => &[
                "Graph shows how traffic and network health change over time.",
                "Compare RX/TX rates, observed RTT and loss, and application protocol share.",
            ],
            (Self::Graph, Lang::Zh) => &[
                "流量图展示流量与网络健康随时间的变化。",
                "比较收/发速率、观测 RTT 与丢包，以及应用协议占比。",
            ],
            (Self::HostSockets, Lang::En) => &[
                "Host shows the operating system's sockets, even without captured packets.",
                "Sockets lists TCP listeners and UDP bound endpoints, plus TCP state totals.",
            ],
            (Self::HostSockets, Lang::Zh) => &[
                "主机显示操作系统的套接字，即使没有捕获到数据包。",
                "套接字列出 TCP 监听者与 UDP 绑定端点，以及 TCP 状态总量。",
            ],
            (Self::Health, Lang::En) => &[
                "Health brings together TCP handshakes, resets and ICMP errors, interface drops, DNS replies, and capture quality.",
                "Space expands evidence inline. Browse each item with j/k or the arrows. v/V switches sections and preserves your place.",
                "TCP attempts cover five minutes. Capture drops are session totals. Other findings use the selected window.",
            ],
            (Self::Health, Lang::Zh) => &[
                "健康汇总了 TCP 握手、重置与 ICMP 错误、接口丢包、DNS 应答及捕获质量。",
                "空格内联展开证据。用 j/k 或方向键浏览各项。v/V 切换分区并保留位置。",
                "TCP 尝试覆盖五分钟。捕获丢包为会话总量。其他发现使用所选窗口。",
            ],
            (Self::HostInterfaces, Lang::En) => &[
                "Host shows the operating system's network interfaces and their counters.",
                "Interfaces lists addresses, traffic rates, packet totals, errors, and drops.",
            ],
            (Self::HostInterfaces, Lang::Zh) => &[
                "主机显示操作系统的网络接口及其计数器。",
                "接口列出地址、流量速率、包总量、错误与丢包。",
            ],
            (Self::HostDns, Lang::En) => &[
                "DNS tracks lookups and replies seen in captured unicast UDP traffic.",
                "Use it to spot slow or failed lookups and the most queried names.",
                "These are passive observations; encrypted DNS and cached answers are not shown.",
            ],
            (Self::HostDns, Lang::Zh) => &[
                "DNS 跟踪在捕获的单播 UDP 流量中看到的查询与应答。",
                "用它发现缓慢或失败的查询，以及查询最多的名称。",
                "这些是被动的观测；加密 DNS 与缓存应答不显示。",
            ],
        }
    }
}

/// Help overlay. Its state lives in `UiState` so opening it does not replace
/// the active tab or lose the user's position in that tab.
pub(in crate::ui) struct HelpOverlay;

impl Component for HelpOverlay {
    fn draw(
        &mut self,
        f: &mut Frame,
        area: Rect,
        ctx: &ComponentContext<'_>,
        _click_regions: &mut ClickableRegions,
    ) -> Result<()> {
        draw_help_overlay(f, ctx.ui_state, area)
    }

    fn handle_key(&mut self, key: KeyEvent, ctx: &mut HandlerContext<'_>) -> Option<Vec<Effect>> {
        match (key.code, key.modifiers) {
            (KeyCode::Char('h'), _) | (KeyCode::Esc, _) => {
                ctx.ui_state.show_help = false;
                ctx.ui_state.help_scroll.reset();
                Some(Vec::new())
            }
            // Every key GLOBAL_KEYS advertises must stay live while the
            // overlay is open: quit, clear, and tab navigation fall through
            // to the global fallback in main.rs. Tab switches leave the
            // overlay up and it re-renders for the newly active view.
            (KeyCode::Char('q'), _)
            | (KeyCode::Char('c'), KeyModifiers::CONTROL)
            | (KeyCode::Char('x'), _)
            | (KeyCode::Char('L'), KeyModifiers::NONE | KeyModifiers::SHIFT)
            | (KeyCode::Tab, _)
            | (KeyCode::BackTab, _)
            | (KeyCode::Char('[' | ']'), KeyModifiers::NONE)
            | (KeyCode::Char('1'..='5'), KeyModifiers::NONE)
            | (KeyCode::Left | KeyCode::Right | KeyCode::Char('b' | 'f'), KeyModifiers::ALT) => {
                None
            }
            _ => {
                let page = ctx.ui_state.help_scroll.viewport_rows() as usize;
                try_handle_pane_scroll(key, page, &mut ctx.ui_state.help_scroll)
                    .or_else(|| Some(Vec::new()))
            }
        }
    }

    fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        ctx: &mut HandlerContext<'_>,
    ) -> Option<Vec<Effect>> {
        if let MouseEventKind::Down(_) = mouse.kind {
            // A click anywhere dismisses the overlay (the mouse equivalent
            // of Esc); claiming the event also keeps the click from
            // activating controls in the obscured view. Mirror the
            // click preamble in main.rs that this claim short-circuits:
            // a click cancels pending confirmations everywhere else too.
            ctx.ui_state.show_help = false;
            ctx.ui_state.help_scroll.reset();
            ctx.ui_state.quit_confirmation = false;
            ctx.ui_state.clear_confirmation = false;
            return Some(Vec::new());
        }
        // Wheel scrolling via the shared pane helper; Moved/Drag/Up stay
        // unclaimed so pointer motion does not force redraws.
        try_handle_pane_wheel(mouse, &mut ctx.ui_state.help_scroll)
    }
}

type HelpRow = (&'static str, &'static str, &'static str);

// Only list keys here that the overlay's `handle_key` lets fall through
// to the global fallback in main.rs, so everything this section
// advertises works while the overlay is open.
const GLOBAL_KEYS: &[HelpRow] = &[
    ("Tab, ]", "Next tab", "下一个标签页"),
    ("Shift+Tab, [", "Previous tab", "上一个标签页"),
    (
        "1-5",
        "Jump to Overview, Details, Activity, Graph, or Health & Host",
        "跳转到总览、详情、活动、流量图或健康与主机",
    ),
    (
        "Alt+←, Alt+→",
        "Back or forward through visited tabs",
        "在已访问标签页间前进或后退",
    ),
    (
        "L",
        "Toggle the interface language (English/中文)",
        "切换界面语言（英文/中文）",
    ),
    (
        "x",
        "Clear all connections (press twice)",
        "清空全部连接（按两次）",
    ),
    ("h, Esc", "Close this help overlay", "关闭此帮助界面"),
    (
        "q",
        "Quit application (press twice to confirm)",
        "退出程序（按两次确认）",
    ),
    ("Ctrl+C", "Quit immediately", "立即退出"),
];

const CONNECTION_NAV_KEYS: &[HelpRow] = &[
    (
        "↑/k, ↓/j",
        "Select previous or next connection",
        "选择上一个或下一个连接",
    ),
    (
        "g, G",
        "Jump to first or last connection",
        "跳转到第一个或最后一个连接",
    ),
    ("Page Up/Down", "Move by one page", "按页移动"),
    ("Ctrl+B/F", "Move by one page", "按页移动"),
];

const OVERVIEW_KEYS: &[HelpRow] = &[
    (
        "i",
        "Show or hide System sidebar on wide terminals",
        "在宽终端显示或隐藏系统侧栏",
    ),
    (
        "Enter",
        "Open the selected connection in Details",
        "在详情中打开所选连接",
    ),
    ("/", "Enter filter mode", "进入过滤模式"),
    ("Esc", "Clear the active filter", "清除当前过滤"),
    ("c", "Copy the selected remote address", "复制所选远端地址"),
    (
        "p",
        "Toggle service names and port numbers",
        "切换服务名与端口号",
    ),
    (
        "d",
        "Toggle hostnames and IP addresses",
        "切换主机名与 IP 地址",
    ),
    (
        "s, S",
        "Change sort column or direction",
        "切换排序列或排序方向",
    ),
    ("a", "Toggle process grouping", "切换按进程分组"),
    (
        "Space",
        "Expand or collapse the selected group",
        "展开或折叠所选分组",
    ),
    (
        "←/→, l",
        "Collapse or expand the selected group",
        "折叠或展开所选分组",
    ),
    ("t", "Toggle historic connections", "切换显示历史连接"),
    (
        "System section",
        "Scroll with j/k, Page Up/Down, or the mouse wheel",
        "用 j/k、Page Up/Down 或鼠标滚轮滚动",
    ),
    (
        "r",
        "Reset grouping, sorting, filter, and history",
        "重置分组、排序、过滤与历史",
    ),
];

const FILTER_EXAMPLES: &[HelpRow] = &[
    (
        "/google",
        "Search all connection fields",
        "搜索所有连接字段",
    ),
    ("/port:22", "Match port 22 exactly", "精确匹配端口 22"),
    (
        "/src:192.168",
        "Match a source address prefix",
        "匹配源地址前缀",
    ),
    ("/dst:github.com", "Match a destination", "匹配目标"),
    ("/process:firefox", "Match a process name", "匹配进程名"),
    ("/pid:1234", "Match an exact process ID", "匹配指定进程 ID"),
    (
        "/state:established",
        "Match connection state",
        "匹配连接状态",
    ),
    (
        "/port:/22/",
        "Regex port match (22, 220, 5522, ...)",
        "正则匹配端口（22、220、5522…）",
    ),
    (
        "/sni:/.*github.*/",
        "Regex SNI match; /.../ works on any field",
        "正则匹配 SNI；/.../ 可作用于任意字段",
    ),
];

const OVERVIEW_MOUSE: &[HelpRow] = &[
    ("Click row", "Select a connection", "点击行选择连接"),
    (
        "Double-click row",
        "Open connection details",
        "双击行打开连接详情",
    ),
    (
        "Double-click group",
        "Expand or collapse a process group",
        "双击分组以展开或折叠进程组",
    ),
    (
        "Scroll wheel",
        "Navigate the connection list",
        "滚轮浏览连接列表",
    ),
];

// Shown for both Overview and Details: the Details tab keeps the
// connection table (and its Health column) above the cards.
const CONNECTION_DISPLAY: &[HelpRow] = &[
    ("Full color", "Active connection", "彩色：活动连接"),
    (
        "Countdown",
        "Idle; the ▎ stripe and ↓/↑ countdown run yellow to red until removal",
        "空闲：▎ 条纹与 ↓/↑ 倒计时由黄变红直至移除",
    ),
    ("Gray", "Historic closed connection", "灰色：历史已关闭连接"),
    (
        "~name",
        "Hostname inferred from an observed DNS response",
        "由观察到的 DNS 应答推断的主机名",
    ),
    (
        "App column",
        "Application protocol, SNI, or HTTP Host",
        "应用协议、SNI 或 HTTP 主机",
    ),
    (
        "R3/O1",
        "Health for TCP: retransmits and out-of-order packets",
        "TCP 健康度：重传与乱序包",
    ),
    (
        "R1/V0",
        "Health for QUIC: Retry and Version Negotiation packets",
        "QUIC 健康度：Retry 与版本协商包",
    ),
    (
        "R2/T1",
        "Health for UDP requests: retries and timeouts",
        "UDP 请求健康度：重试与超时",
    ),
    (
        "ok, -",
        "Healthy connection, or an ungraded protocol",
        "健康连接，或未评级协议",
    ),
    (
        "R+",
        "Counts of 10 or more; Details has the exact numbers",
        "数量达到 10 及以上；详情中有精确数值",
    ),
    (
        "Trend",
        "8s throughput sparkline; color shows RX, TX, or mixed traffic",
        "8 秒吞吐量迷你曲线；颜色表示收、发或混合流量",
    ),
];

const DETAILS_KEYS: &[HelpRow] = &[
    (
        "↑/k, ↓/j",
        "Show the previous or next connection",
        "显示上一个或下一个连接",
    ),
    (
        "g, G",
        "Show the first or last connection",
        "显示第一个或最后一个连接",
    ),
    (
        "Page Up/Down",
        "Move through connections by one page",
        "按页浏览连接",
    ),
    (
        "Ctrl+B/F",
        "Move through connections by one page",
        "按页浏览连接",
    ),
    ("c", "Copy the remote address", "复制远端地址"),
    (
        "Esc",
        "Return to the source finding or Overview",
        "返回来源发现或总览",
    ),
];

const DETAILS_CONCEPTS: &[HelpRow] = &[
    (
        "Window Size",
        "Advertised receive windows: ↓ this host's, ↑ the remote's",
        "通告的接收窗口：↓ 本主机，↑ 远端",
    ),
    (
        "unknown window",
        "Scaling is announced only in a handshake rustnet did not see",
        "窗口缩放仅在 rustnet 未观测到的握手中通告",
    ),
    (
        "Initial RTT",
        "Blank without a captured handshake; Live RTT still measures",
        "缺少抓取的握手时留空；实时 RTT 仍会测量",
    ),
];

const DETAILS_MOUSE: &[HelpRow] = &[
    ("Click field", "Copy that field's value", "点击字段复制其值"),
    (
        "Click connection",
        "Select a connection in the continuity strip",
        "在连续性条带中选择连接",
    ),
    (
        "Scroll wheel",
        "Previous / next connection",
        "上一个 / 下一个连接",
    ),
];

const ACTIVITY_KEYS: &[HelpRow] = &[
    (
        "↑/k, ↓/j",
        "Select a row; scroll Capture or details",
        "选择行；滚动采集或详情",
    ),
    (
        "Page Up/Down",
        "Move by one visible page (also Ctrl+B/F)",
        "按可见页移动（亦可用 Ctrl+B/F）",
    ),
    (
        "Home/End, g/G",
        "Jump to the first or last row",
        "跳转到第一行或最后一行",
    ),
    (
        "Enter",
        "Application summary, then PID list, then process details",
        "应用汇总，再 PID 列表，最后进程详情",
    ),
    (
        "Click / double-click",
        "Select / inspect an application or process",
        "选择 / 查看应用或进程",
    ),
    (
        "Scroll wheel",
        "Navigate the table or scroll the pane under the pointer",
        "浏览表格或滚动指针下方窗格",
    ),
    (
        "o",
        "Open scoped Overview connections, including history",
        "打开作用域内的总览连接（含历史）",
    ),
    (
        "d",
        "Toggle Egress (TX) and Ingress (RX)",
        "切换出站 (TX) 与入站 (RX)",
    ),
    ("s", "Cycle the traffic sort column", "循环切换流量排序列"),
    ("S", "Reverse the sort direction", "反转排序方向"),
    (
        "Esc",
        "Back one level; from applications return to Overview",
        "回退一级；从应用返回总览",
    ),
];

const ACTIVITY_CONCEPTS: &[HelpRow] = &[
    (
        "2s Avg TX/RX",
        "Sort and show averaged rates with s for steadier ordering",
        "用 s 排序并显示平均速率，使排序更稳定",
    ),
    (
        "Applications",
        "Traffic grouped by process name; PIDs are inside details",
        "按进程名分组流量；PID 在详情内",
    ),
    (
        "Scope",
        "All captured traffic; Overview filters do not apply",
        "全部已捕获流量；总览过滤不适用",
    ),
    (
        "Attribution",
        "Mapped share of retained traffic, not the 60s window",
        "保留流量的已映射占比，而非 60 秒窗口",
    ),
    (
        "Conns",
        "Active connections / retained connections",
        "活动连接 / 保留连接",
    ),
    (
        "Interfaces",
        "Browse counters in Health & Host > Interfaces",
        "在「健康与主机 > 接口」中查看计数器",
    ),
    (
        "60s coverage",
        "Captured connection traffic divided by interface traffic",
        "已捕获连接流量除以接口流量",
    ),
    (
        "Retained",
        "Active traffic plus recently closed connections",
        "活动流量加上最近关闭的连接",
    ),
    (
        "Unknown",
        "Traffic that could not be attributed to a process",
        "无法归属到进程的流量",
    ),
    (
        "Top remote peer",
        "Highest-volume peer for the selected direction",
        "所选方向流量最大的对端",
    ),
];

/// Keyboard scrolling shared by every Host pane; listed only while the
/// pane's content has actually outgrown its viewport.
const PANE_SCROLL_KEYS: &[HelpRow] = &[
    ("↑/k, ↓/j", "Scroll one line", "滚动一行"),
    ("Page Up/Down", "Scroll one page", "滚动一页"),
    ("Ctrl+B/F", "Scroll one page", "滚动一页"),
    ("g, G", "Jump to the top or bottom", "跳转到顶部或底部"),
];

const HOST_WINDOW_KEY: HelpRow = (
    "w",
    "Cycle observation window: 60s / 5m / 1h / since startup",
    "循环观测窗口：60 秒 / 5 分 / 1 时 / 自启动",
);

const HOST_SOCKET_KEYS: &[HelpRow] = &[("Esc", "Return to Overview", "返回总览")];

const FINDING_KEYS: &[HelpRow] = &[
    HOST_WINDOW_KEY,
    (
        "↑/k, ↓/j",
        "Select the previous or next heading or evidence item",
        "选择上一个或下一个标题或证据项",
    ),
    (
        "Page Up/Down",
        "Move selection by one page (also Ctrl+B/F)",
        "按页移动选择（亦可用 Ctrl+B/F）",
    ),
    (
        "g, G",
        "Jump selection to the first or last item",
        "将选择跳转到第一项或最后一项",
    ),
    (
        "Space, Enter",
        "Expand or collapse a heading; open a linked item",
        "展开或折叠标题；打开关联项",
    ),
    ("→, l", "Expand the selected heading", "展开所选标题"),
    (
        "←",
        "Return to the heading, then collapse it",
        "返回标题，随后折叠它",
    ),
    (
        "e",
        "Expand all findings needing attention, or collapse all",
        "展开所有需关注的发现，或全部折叠",
    ),
    (
        "c",
        "Copy the selected address, domain, or interface",
        "复制所选地址、域名或接口",
    ),
    (
        "t",
        "Toggle historic connections so closed TCP attempts can open in Details",
        "切换历史连接，使已关闭的 TCP 尝试可在详情中打开",
    ),
    (
        "Click",
        "Toggle a heading, select an item, or follow its trailing link",
        "切换标题、选择项目，或跟随其末尾链接",
    ),
    (
        "Esc",
        "Return from a linked view to the source item, or back to Overview",
        "从关联视图返回来源项，或回到总览",
    ),
];

const HOST_SOCKET_CONCEPTS: &[HelpRow] = &[
    (
        "LISTEN",
        "TCP socket awaiting connections, from the OS socket table",
        "等待连接的 TCP 套接字，来自操作系统套接字表",
    ),
    (
        "BOUND",
        "UDP endpoint; UDP has no LISTEN state",
        "UDP 端点；UDP 无 LISTEN 状态",
    ),
    (
        "Observed RTT",
        "Measured from captured packets, not the socket table",
        "由捕获的数据包测得，而非来自套接字表",
    ),
    (
        "Refresh",
        "The socket inventory rescans every 5 seconds",
        "套接字清单每 5 秒重新扫描",
    ),
];

const TCP_HEALTH_CONCEPTS: &[HelpRow] = &[
    (
        "Window & Scope",
        "Outbound SYNs over fixed 5m (ignores Host window/filters; excludes inbound/midstream)",
        "固定 5 分钟的出站 SYN（忽略主机窗口/过滤器；排除入站/中途）",
    ),
    (
        "Outcomes",
        "Established (SYN-ACK + ACK), Reset (peer RST+ACK), No handshake (10s, not proof of loss), Superseded",
        "已建立（SYN-ACK + ACK）、已重置（对端 RST+ACK）、无握手（10 秒，非丢包证明）、已被取代",
    ),
    (
        "Anomalies",
        "Unexpected ACK or invalid SYN-ACK; may still recover (counted as recovered successes)",
        "异常 ACK 或无效 SYN-ACK；仍可能恢复（计为已恢复的成功）",
    ),
    (
        "Statuses",
        "Not observed, checking (pending != failure), healthy, recovered anomalies, degraded, incomplete evidence",
        "未观测、检查中（等待≠失败）、健康、已恢复异常、退化、证据不完整",
    ),
    (
        "Incomplete",
        "Capture errors, drops since clear, capacity omissions (not failures), or superseded attempts",
        "捕获错误、清空后的丢包、容量省略（非失败），或已被取代的尝试",
    ),
    (
        "Worst",
        "Highest reset/incomplete fraction, then count and anomalies; healthy IPv6 cannot hide IPv4 issues",
        "重置/不完整占比最高，其次为数量与异常；健康的 IPv6 无法掩盖 IPv4 问题",
    ),
    (
        "Limits",
        "Missing packets or local cancellation can mislead; does not diagnose NAT, TLS, app, or QUIC",
        "缺失数据包或本地取消可能误导；无法诊断 NAT、TLS、应用或 QUIC",
    ),
    (
        "Details",
        "Full endpoints in Findings > TCP handshakes; recent ACK evidence in tcp_attempts JSON",
        "完整端点在「发现 > TCP 握手」；最近 ACK 证据在 tcp_attempts JSON",
    ),
];

const INTERFACE_KEYS: &[HelpRow] = &[
    HOST_WINDOW_KEY,
    (
        "Esc",
        "Return to the source finding or Overview",
        "返回来源发现或总览",
    ),
];

const INTERFACE_CONCEPTS: &[HelpRow] = &[
    (
        "Errors/drops",
        "Selected-window increments / OS cumulative total",
        "所选窗口增量 / 操作系统累计总量",
    ),
    (
        "Baseline",
        "Existing OS errors are excluded from observed increments",
        "已有操作系统错误不计入观测增量",
    ),
    (
        "Clear",
        "Resets observed history; OS totals remain unchanged",
        "重置观测历史；操作系统总量不变",
    ),
    (
        "Live",
        "Rates stay live; packet counts are OS totals",
        "速率保持实时；包数为操作系统总量",
    ),
];

const DNS_KEYS: &[HelpRow] = &[
    (
        "w",
        "Cycle observation window: 60s / 5m / 1h / since startup",
        "循环观测窗口：60 秒 / 5 分 / 1 时 / 自启动",
    ),
    ("o", "Cycle question sort metric", "循环问题排序指标"),
    (
        "Esc",
        "Return to the source finding or Overview",
        "返回来源发现或总览",
    ),
];

const DNS_CONCEPTS: &[HelpRow] = &[
    (
        "Window",
        "Host uses 60s / 5m / 1h / startup; Overview uses 60s",
        "主机使用 60 秒 / 5 分 / 1 时 / 自启动；总览使用 60 秒",
    ),
    (
        "Session",
        "Cumulative totals since startup/clear; ~percentiles are estimates",
        "自启动/清空以来的累计总量；~百分位为估算值",
    ),
    (
        "History",
        "Recent issues retain up to 64 observations for 15 minutes",
        "近期问题最多保留 64 条观测，持续 15 分钟",
    ),
    (
        "Health",
        "Recent outcomes and latency; NXDOMAIN alone is not a failure",
        "近期结果与延迟；仅 NXDOMAIN 不算失败",
    ),
    (
        "Failures",
        "SERVFAIL, REFUSED, other error codes, and timeouts",
        "SERVFAIL、REFUSED、其他错误码与超时",
    ),
    (
        "NXDOMAIN",
        "The resolver replied that the question name does not exist",
        "解析器应答该查询名不存在",
    ),
    (
        "NODATA",
        "The name exists but has no answer of the requested type",
        "该名称存在但没有所请求类型的应答",
    ),
    (
        "Response time",
        "Outgoing queries paired with replies by transaction ID",
        "按事务 ID 将出站查询与应答配对",
    ),
    (
        "Timeout",
        "An outgoing query had no matching reply within 10 seconds",
        "出站查询在 10 秒内无匹配应答",
    ),
];

const GRAPH_KEYS: &[HelpRow] = &[
    (
        "Traffic fill",
        "Sampled rates, preserved peaks, automatic linear scales",
        "采样速率、保留峰值、自动线性刻度",
    ),
    (
        "2s avg",
        "Time-weighted rate over up to two seconds of observations",
        "至多两秒观测的时间加权速率",
    ),
    (
        "m",
        "Toggle mirrored (RX up / TX down) and split traffic graphs",
        "切换镜像（收上/发下）与分割流量图",
    ),
    (
        "j/k, ↑/↓",
        "Scroll TCP states when the Health panel overflows",
        "当健康面板溢出时滚动 TCP 状态",
    ),
    (
        "PgUp/PgDn",
        "Scroll TCP states by one page",
        "按页滚动 TCP 状态",
    ),
    ("Esc", "Return to Overview", "返回总览"),
    (
        "Live view",
        "Charts update automatically; larger terminals show all sections",
        "图表自动更新；更大的终端显示全部分区",
    ),
];

const ROW_INDENT: &str = "  ";
const COLUMN_GAP: &str = "  ";

fn key_column_width(rows: &[HelpRow]) -> usize {
    rows.iter()
        .map(|(key, _, _)| key.chars().count())
        .max()
        .unwrap_or(0)
}

fn tick_line(title: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled("▎", theme::fg(theme::accent())),
        Span::styled(
            format!(" {title}"),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ])
}

fn column_row(
    key: &str,
    en: &'static str,
    zh: &'static str,
    lang: Lang,
    width: usize,
) -> Line<'static> {
    Line::from(vec![
        Span::raw(ROW_INDENT),
        Span::styled(format!("{key:<width$}"), theme::key_hint()),
        Span::raw(COLUMN_GAP),
        Span::styled(pick(lang, en, zh), theme::key_hint_label()),
    ])
}

/// Action rows for one Host pane: scrolling keys and the wheel row appear
/// only while the pane really scrolls, mirroring the status-bar hints.
fn host_pane_rows(
    actions: &[HelpRow],
    can_scroll: bool,
    wheel_en: &'static str,
    wheel_zh: &'static str,
) -> Vec<HelpRow> {
    let mut rows = Vec::new();
    if can_scroll {
        rows.extend_from_slice(PANE_SCROLL_KEYS);
    }
    rows.extend_from_slice(actions);
    if can_scroll {
        rows.push(("Scroll wheel", wheel_en, wheel_zh));
    }
    rows
}

fn push_section(out: &mut Vec<Line<'static>>, title: &'static str, rows: &[HelpRow], lang: Lang) {
    out.push(Line::from(""));
    out.push(tick_line(title));
    let width = key_column_width(rows);
    out.extend(
        rows.iter()
            .map(|&(key, en, zh)| column_row(key, en, zh, lang, width)),
    );
}

fn help_lines(context: HelpContext, ui_state: &UiState) -> Vec<Line<'static>> {
    let lang = ui_state.lang;
    let mut lines = context
        .introduction(lang)
        .iter()
        .map(|&text| Line::from(Span::styled(text, theme::key_hint_label())))
        .collect::<Vec<_>>();

    if ui_state.section_navigation {
        let (hint_key, hint_en, hint_zh) = if context == HelpContext::Details {
            (
                crate::ui::sections::SECTION_KEYS,
                "Next/previous information page or section; click a section to select it",
                "下一个/上一个信息页或分区；点击分区以选择",
            )
        } else {
            (
                crate::ui::sections::SECTION_KEYS,
                "Next/previous section; click a section name to select it",
                "下一个/上一个分区；点击分区名以选择",
            )
        };
        push_section(
            &mut lines,
            pick(lang, "Sections", "分区"),
            &[(hint_key, hint_en, hint_zh)],
            lang,
        );
    }
    match context {
        HelpContext::Overview => {
            push_section(
                &mut lines,
                pick(lang, "Connection Navigation", "连接导航"),
                CONNECTION_NAV_KEYS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Overview Actions", "总览操作"),
                OVERVIEW_KEYS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "TCP Handshake Health", "TCP 握手健康"),
                TCP_HEALTH_CONCEPTS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Connection Display", "连接显示"),
                CONNECTION_DISPLAY,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Filter Examples", "过滤示例"),
                FILTER_EXAMPLES,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Mouse", "鼠标"),
                OVERVIEW_MOUSE,
                lang,
            );
        }
        HelpContext::Details => {
            push_section(
                &mut lines,
                pick(lang, "Details Actions", "详情操作"),
                DETAILS_KEYS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Transport Health", "传输健康"),
                DETAILS_CONCEPTS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Connection Display", "连接显示"),
                CONNECTION_DISPLAY,
                lang,
            );
            push_section(&mut lines, pick(lang, "Mouse", "鼠标"), DETAILS_MOUSE, lang);
        }
        HelpContext::Activity => {
            push_section(
                &mut lines,
                pick(lang, "Activity Actions", "活动操作"),
                ACTIVITY_KEYS,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Activity Concepts", "活动概念"),
                ACTIVITY_CONCEPTS,
                lang,
            );
        }
        HelpContext::Graph => {
            push_section(&mut lines, pick(lang, "Graph", "流量图"), GRAPH_KEYS, lang);
        }
        HelpContext::HostSockets => {
            let rows = host_pane_rows(
                HOST_SOCKET_KEYS,
                ui_state.host_sockets_scroll.can_scroll(),
                "Scroll the endpoint table",
                "滚动端点表",
            );
            push_section(
                &mut lines,
                pick(lang, "Socket Actions", "套接字操作"),
                &rows,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Socket Concepts", "套接字概念"),
                HOST_SOCKET_CONCEPTS,
                lang,
            );
        }
        HelpContext::Health => {
            push_section(
                &mut lines,
                pick(lang, "Health Actions", "健康操作"),
                FINDING_KEYS,
                lang,
            );
            push_section(
                &mut lines,
                pick(
                    lang,
                    "Finding colors (default theme)",
                    "发现颜色（默认主题）",
                ),
                &[
                    (
                        "Order",
                        "Errors first, then warnings. Ties keep their category order.",
                        "先错误后警告；并列保持类别顺序。",
                    ),
                    (
                        "Selection",
                        "Your selected item stays selected when findings change order.",
                        "发现顺序变化时所选项目保持选中。",
                    ),
                    (
                        "Green",
                        "Healthy TCP handshakes or responsive DNS",
                        "健康的 TCP 握手或响应正常的 DNS",
                    ),
                    (
                        "Yellow",
                        "Degraded health, packet drops or incomplete evidence",
                        "健康退化、丢包或证据不完整",
                    ),
                    (
                        "Red",
                        "Observed failures, such as DNS timeouts or capture failure",
                        "观测到的失败，如 DNS 超时或捕获失败",
                    ),
                    (
                        "Muted",
                        "Checking or no observations yet",
                        "检查中或尚无观测",
                    ),
                ],
                lang,
            );
            if ui_state.health_scroll.can_scroll() {
                push_section(
                    &mut lines,
                    pick(lang, "Scrolling", "滚动"),
                    &[(
                        "wheel",
                        "Scroll the findings list independently of selection",
                        "独立于选择滚动发现列表",
                    )],
                    lang,
                );
            }
            push_section(
                &mut lines,
                pick(lang, "TCP Attempt Health", "TCP 尝试健康"),
                TCP_HEALTH_CONCEPTS,
                lang,
            );
        }
        HelpContext::HostInterfaces => {
            let rows = host_pane_rows(
                INTERFACE_KEYS,
                ui_state.interfaces_scroll.can_scroll(),
                "Scroll interface details",
                "滚动接口详情",
            );
            push_section(
                &mut lines,
                pick(lang, "Interface Actions", "接口操作"),
                &rows,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "Interface Counts", "接口计数"),
                INTERFACE_CONCEPTS,
                lang,
            );
        }
        HelpContext::HostDns => {
            let rows = host_pane_rows(
                DNS_KEYS,
                ui_state.dns_questions_scroll.can_scroll(),
                "Scroll question names",
                "滚动查询名",
            );
            push_section(
                &mut lines,
                pick(lang, "DNS Actions", "DNS 操作"),
                &rows,
                lang,
            );
            push_section(
                &mut lines,
                pick(lang, "DNS Concepts", "DNS 概念"),
                DNS_CONCEPTS,
                lang,
            );
        }
    }
    push_section(&mut lines, pick(lang, "Global", "全局"), GLOBAL_KEYS, lang);
    lines.push(Line::from(""));
    lines
}

/// Popup width: near-full width on small terminals, capped for readability.
fn overlay_width(area: Rect) -> u16 {
    area.width.saturating_sub(4).max(1).min(area.width).min(92)
}

fn overlay_area(area: Rect, width: u16, content_rows: usize) -> Rect {
    if area.width == 0 || area.height == 0 {
        return area;
    }
    let available_height = area.height.saturating_sub(2).max(1).min(area.height);
    let content_rows = u16::try_from(content_rows).unwrap_or(u16::MAX);
    let height = available_height.min(content_rows.saturating_add(2).min(32));
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

fn help_shadow(
    block: ratatui::widgets::Block<'_>,
    enabled: bool,
    no_color: bool,
) -> ratatui::widgets::Block<'_> {
    if enabled && !no_color {
        block.shadow(
            ratatui::widgets::Shadow::overlay()
                .style(theme::fg(theme::faint()).add_modifier(ratatui::style::Modifier::DIM)),
        )
    } else {
        block
    }
}

pub(in crate::ui) fn draw_help_overlay(
    f: &mut Frame,
    ui_state: &UiState,
    area: Rect,
) -> Result<()> {
    if area.width == 0 || area.height == 0 {
        return Ok(());
    }
    let context = HelpContext::from_state(ui_state);
    let mut lines = help_lines(context, ui_state);
    let total_lines = lines.len();

    let width = overlay_width(area);
    // Room the text really gets: borders (2) + horizontal padding (2) +
    // the gutter (2) that keeps text clear of the scrollbar thumb.
    let text_width = width.saturating_sub(6);
    // Wrap-aware extent: on narrow popups lines wrap, so the popup height
    // and the scroll range must count rendered rows, not source lines,
    // or the tail of the help would be unreachable.
    let content_rows = if text_width == 0 {
        total_lines
    } else {
        Paragraph::new(lines.clone())
            .wrap(Wrap { trim: false })
            .line_count(text_width)
    };
    let popup = overlay_area(area, width, content_rows);
    if popup.width == 0 || popup.height == 0 {
        return Ok(());
    }

    let base_block = panel_block(format!(
        " {} · {} ",
        pick(ui_state.lang, "Help", "帮助"),
        context.title(ui_state.lang)
    ))
    .padding(Padding::horizontal(1));
    let base_block = help_shadow(
        base_block,
        crate::ui::POPUP_SHADOW.load(std::sync::atomic::Ordering::Relaxed),
        crate::ui::NO_COLOR.load(std::sync::atomic::Ordering::Relaxed),
    );
    let inner = base_block.inner(popup);
    let max_scroll = u16::try_from(content_rows)
        .unwrap_or(u16::MAX)
        .saturating_sub(inner.height);
    let scroll = ui_state.help_scroll.clamp_for_render(max_scroll);
    ui_state.help_scroll.record_viewport(inner.height);

    // The edge fade indexes into the source lines, which only lines up
    // with rendered rows while nothing wraps; skip the cosmetic fade
    // otherwise.
    if content_rows == total_lines {
        fade_scroll_edges(&mut lines, scroll, inner.height);
    }

    f.render_widget(Clear, popup);
    f.render_widget(base_block, popup);
    let text_area = Rect {
        width: inner.width.saturating_sub(2),
        ..inner
    };
    let help = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0));
    f.render_widget(help, text_area);
    draw_scrollbar(
        f,
        inner,
        content_rows,
        scroll as usize,
        inner.height as usize,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_app;
    use crate::ui::test_support::{empty_ctx, render};

    fn plain_text(ui_state: &UiState) -> String {
        help_lines(HelpContext::from_state(ui_state), ui_state)
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn optional_shadow_preserves_text_and_respects_no_color() {
        use crate::ui::test_support::render_buffer;
        use ratatui::{
            layout::Rect,
            style::Modifier,
            widgets::{Block, Paragraph},
        };
        let render = |enabled, no_color| {
            render_buffer(20, 10, |f| {
                f.render_widget(
                    Paragraph::new(vec![Line::from("abcdefghijklmnopqrst"); 10]),
                    f.area(),
                );
                f.render_widget(
                    super::help_shadow(Block::bordered(), enabled, no_color),
                    Rect::new(2, 2, 10, 4),
                );
            })
        };
        let plain = render(false, false);
        let shadow = render(true, false);
        assert_eq!(plain[(12, 4)].symbol(), shadow[(12, 4)].symbol());
        assert!(!plain[(12, 4)].modifier.contains(Modifier::DIM));
        assert!(shadow[(12, 4)].modifier.contains(Modifier::DIM));
        assert_eq!(plain, render(true, true));
    }

    #[test]
    fn host_help_lists_scroll_keys_only_when_the_pane_scrolls() {
        for host_view in [HostView::Sockets, HostView::Interfaces, HostView::Dns] {
            let mut state = UiState {
                selected_tab: 4,
                host_view,
                section_navigation: true,
                ..UiState::default()
            };
            let fits = plain_text(&state);
            assert!(!fits.contains("Scroll one line"));
            assert!(!fits.contains("Scroll wheel"));
            assert!(fits.contains(crate::ui::sections::SECTION_KEYS));
            assert!(
                fits.contains("Return to Overview")
                    || fits.contains("Return to the source finding or Overview")
            );
            assert!(!fits.contains("Switch Host view"));
            assert!(!fits.contains("Show interface details"));
            assert_eq!(
                fits.contains("Cycle question sort metric"),
                host_view == HostView::Dns
            );

            state.host_scroll_mut().clamp_for_render(3);
            let outgrown = plain_text(&state);
            assert!(outgrown.contains("Scroll one line"));
            assert!(outgrown.contains("Scroll wheel"));
        }
    }

    #[test]
    fn overview_help_contains_filtering() {
        let text = plain_text(&UiState::default());
        assert!(text.contains("Filter Examples"));
        assert!(text.contains("/port:22"));
    }

    #[test]
    fn each_view_introduces_its_purpose() {
        let state = UiState::default();
        for (context, purpose) in [
            (HelpContext::Overview, "connection browser"),
            (HelpContext::Details, "selected connection"),
            (HelpContext::Activity, "compares captured traffic"),
            (HelpContext::Graph, "change over time"),
            (HelpContext::Health, "Health brings together"),
            (HelpContext::HostSockets, "operating system's sockets"),
            (HelpContext::HostInterfaces, "network interfaces"),
            (HelpContext::HostDns, "tracks lookups and replies"),
        ] {
            let first_line = &help_lines(context, &state)[0];
            assert!(first_line.spans[0].content.contains(purpose));
        }

        let activity = help_lines(HelpContext::Activity, &state);
        let direction = &activity[2].spans[0].content;
        assert!(direction.contains("Egress (TX) is outgoing traffic"));
        assert!(direction.contains("ingress (RX) is incoming traffic to this device"));

        let dns = help_lines(HelpContext::HostDns, &state);
        assert!(dns[2].spans[0].content.contains("passive observations"));
    }

    #[test]
    fn details_help_excludes_overview_actions() {
        let state = UiState {
            selected_tab: 1,
            ..UiState::default()
        };
        let text = plain_text(&state);
        assert!(text.contains("Details Actions"));
        // The connection table (and its Health column) stays visible on
        // Details, so its display legend is shared with Overview.
        assert!(text.contains("Connection Display"));
        assert!(!text.contains("Filter Examples"));
        assert!(!text.contains("process grouping"));
    }

    #[test]
    fn host_subviews_have_distinct_help() {
        let sockets = UiState {
            selected_tab: 4,
            host_view: HostView::Sockets,
            ..UiState::default()
        };
        let text = plain_text(&sockets);
        assert!(text.contains("Socket Actions"));
        assert!(!text.contains("TCP Attempt Health"));
        assert!(!text.contains("Health Actions"));
        let text = plain_text(&UiState {
            host_view: HostView::Findings,
            ..sockets
        });
        assert!(text.contains("Health Actions"));
        assert!(text.contains("TCP Attempt Health"));
        assert!(text.contains("may still recover"));
        assert!(text.contains("not proof of loss"));
        let overview = plain_text(&UiState::default());
        for (label, description, _) in TCP_HEALTH_CONCEPTS {
            assert!(text.contains(label) && text.contains(description));
            assert!(overview.contains(label) && overview.contains(description));
        }
        assert!(!text.contains("Interface Actions"));

        let interfaces = UiState {
            selected_tab: 4,
            host_view: HostView::Interfaces,
            ..UiState::default()
        };
        let text = plain_text(&interfaces);
        assert!(text.contains("Interface Actions"));
        assert!(!text.contains("Socket Actions"));
    }

    #[test]
    fn overlay_stays_inside_small_areas() {
        let parent = Rect::new(3, 4, 8, 3);
        let popup = overlay_area(parent, overlay_width(parent), 50);
        assert!(popup.x >= parent.x && popup.y >= parent.y);
        assert!(popup.right() <= parent.right());
        assert!(popup.bottom() <= parent.bottom());
    }

    #[test]
    fn overlay_renders_on_a_minimal_terminal() {
        let ui_state = UiState {
            show_help: true,
            ..UiState::default()
        };
        render(8, 3, |frame| {
            draw_help_overlay(frame, &ui_state, frame.area()).expect("draw help overlay")
        });
    }

    #[test]
    fn closing_help_preserves_the_underlying_view() {
        let app = test_app();
        let mut ui_state = UiState {
            selected_tab: 1,
            show_help: true,
            filter_query: "port:443".to_string(),
            ..UiState::default()
        };
        let click_regions = ClickableRegions::default();
        let mut ctx = empty_ctx(&app, &mut ui_state, &click_regions);

        let effects =
            HelpOverlay.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &mut ctx);

        assert!(matches!(effects, Some(effects) if effects.is_empty()));
        assert!(!ctx.ui_state.show_help);
        assert_eq!(ctx.ui_state.selected_tab, 1);
        assert_eq!(ctx.ui_state.filter_query, "port:443");
    }

    #[test]
    fn overlay_consumes_view_actions_but_keeps_quit_global() {
        let app = test_app();
        let mut ui_state = UiState {
            show_help: true,
            ..UiState::default()
        };
        let click_regions = ClickableRegions::default();
        let mut ctx = empty_ctx(&app, &mut ui_state, &click_regions);

        assert!(
            HelpOverlay
                .handle_key(
                    KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
                    &mut ctx,
                )
                .is_some()
        );
        assert!(!ctx.ui_state.filter_mode);
        // Every key the overlay's Global section advertises must fall
        // through (None) so main.rs's global fallback can act on it.
        for key in [
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Left, KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Right, KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT),
            KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT),
        ] {
            assert!(
                HelpOverlay.handle_key(key, &mut ctx).is_none(),
                "{key:?} should fall through to the global fallback"
            );
        }
        assert!(ctx.ui_state.show_help);
    }

    #[test]
    fn click_dismisses_overlay_and_motion_stays_unclaimed() {
        use crossterm::event::MouseButton;

        let app = test_app();
        let mut ui_state = UiState {
            show_help: true,
            quit_confirmation: true,
            ..UiState::default()
        };
        let click_regions = ClickableRegions::default();
        let mut ctx = empty_ctx(&app, &mut ui_state, &click_regions);

        let motion = MouseEvent {
            kind: MouseEventKind::Moved,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        };
        // Pointer motion must stay unclaimed or every move forces a redraw.
        assert!(HelpOverlay.handle_mouse(motion, &mut ctx).is_none());
        assert!(ctx.ui_state.show_help);

        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            ..motion
        };
        assert!(HelpOverlay.handle_mouse(click, &mut ctx).is_some());
        assert!(!ctx.ui_state.show_help);
        assert!(!ctx.ui_state.quit_confirmation);
    }

    #[test]
    fn narrow_overlay_can_scroll_to_the_last_line() {
        fn render_overlay(ui_state: &UiState) -> String {
            render(46, 20, |frame| {
                draw_help_overlay(frame, ui_state, frame.area()).expect("draw help overlay")
            })
        }

        // At this width several help rows wrap onto two rendered rows, so
        // the scroll range must be computed from wrapped rows or the tail
        // of the Global section becomes unreachable.
        let mut ui_state = UiState {
            show_help: true,
            ..UiState::default()
        };
        let first = render_overlay(&ui_state);
        assert!(!first.contains("Quit immediately"));
        ui_state.help_scroll.scroll_to_bottom();
        let bottom = render_overlay(&ui_state);
        assert!(bottom.contains("Quit immediately"));
    }
}
