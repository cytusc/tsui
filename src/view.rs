use crate::{
    api::Readout::*,
    app::{App, LEVELS, Mode::*, TABS, bytes},
};
use ratatui::{
    prelude::*,
    widgets::{List, ListState, Paragraph, Row, Table, TableState, Wrap},
};

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}
fn home_table(f: &mut Frame, area: Rect, a: &mut App, selected: usize) {
    let switch_count = 1 + usize::from(a.linux_gateway);
    let show_switches = area.height >= 6 || selected < switch_count;
    let show_routes = area.height >= 6 || selected >= switch_count;
    let switch_h = if show_switches {
        if show_routes {
            switch_count as u16 + 2
        } else {
            area.height
        }
    } else {
        0
    };
    let [switches, routes] =
        Layout::vertical([Constraint::Length(switch_h), Constraint::Min(0)]).areas(area);
    // Keep the two default policies visible while the category list scrolls.
    let capacity = routes.height.saturating_sub(1) as usize;
    let mut selected = selected;
    let page;
    {
        let entries = a.home_entries();
        let visible: Vec<&crate::home::Entry> =
            if capacity >= 3 && entries.len() > switch_count + capacity {
                let end = entries.len() - 2;
                let slots = capacity - 2;
                let start = if selected >= end {
                    switch_count
                } else {
                    (selected + 1).saturating_sub(slots).max(switch_count)
                };
                if selected >= end {
                    selected = switch_count + slots + (selected - end);
                } else if selected >= switch_count {
                    selected -= start - switch_count;
                }
                let mut visible = Vec::with_capacity(switch_count + slots + 2);
                visible.extend(entries[..switch_count].iter());
                visible.extend(entries[start..start + slots].iter());
                visible.extend(entries[end..].iter());
                visible
            } else {
                entries.iter().collect()
            };
        let narrow = area.width < 56;
        let widths = if narrow {
            [
                Constraint::Length(10),
                Constraint::Min(8),
                Constraint::Length(5),
                Constraint::Length(0),
            ]
        } else {
            [
                Constraint::Length(15),
                Constraint::Length(18),
                Constraint::Length(9),
                Constraint::Min(8),
            ]
        };
        let render = |f: &mut Frame,
                      rect: Rect,
                      range: std::ops::Range<usize>,
                      labels: [&str; 4]| {
            let index = selected
                .checked_sub(range.start)
                .filter(|&i| i < range.len());
            let items = visible[range]
                .iter()
                .map(|e| Row::new(e.cells.iter().map(|s| clean(s))));
            let table = Table::new(items, widths)
                .header(Row::new(labels).cyan().bold())
                .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
                .highlight_symbol("› ")
                .row_highlight_style(Style::new().black().on_cyan().bold());
            f.render_stateful_widget(table, rect, &mut TableState::default().with_selected(index));
        };
        if show_switches {
            render(f, switches, 0..switch_count, ["开关", "状态", "", "说明"]);
        }
        if show_routes {
            render(
                f,
                routes,
                switch_count..visible.len(),
                [
                    "路由",
                    "节点",
                    if narrow { "规则" } else { "我的规则" },
                    "说明",
                ],
            );
        }
        page = routes.height.saturating_sub(1).max(1) as usize;
    }
    a.page = page;
}

fn hints(a: &App) -> &'static str {
    match a.mode {
        Picker => "Enter 切换   t 测速   Esc/h/q 返回",
        Interval | Policy | Strategy => "Enter 选择   Esc 返回",
        Search | Url | Editing(_) => "Enter 提交   Esc 取消",
        Address => "Enter 预览   Esc 返回",
        Preview if a.preview.as_ref().is_some_and(|p| p.row.is_some()) => {
            "Enter 定位规则   e 改地址   ↑↓ 滚动   Esc 返回"
        }
        Preview => "e 改地址   ↑↓ 滚动   Esc 返回",
        Confirm | Apply => "Enter/y 确认   其他键取消",
        Main if a.dns_panel => "e 修改   d 默认   t 检测   c 对比   r 刷新   Esc 返回",
        Main => match a.tab {
            0 if a.linux_gateway => "p 查分流   Enter 操作   s 策略   t 测速   a 订阅   m 模式",
            0 => "p 查分流   Enter 操作   t 测速   a 订阅",
            1 => "Enter 定位规则   D 切换 DNS 记录   / 过滤   Esc 清除",
            2 if a.linux_gateway => "w 网关事件 / 内核日志   v 级别   ↑↓ 回看   G 最新",
            2 => "v 级别   ↑↓ 回看   G 最新",
            3 => "p 查分流   n 新组   s 域名/Geo   a 网段   A 应用   d 删除",
            4 if a.get(Provider)["configured"] == true => "a 替换   u 更新",
            4 => "a 添加订阅",
            _ if a.linux_gateway => "Enter 修改   D 过滤 DNS   保存后需重启内核",
            _ => "Enter 修改   保存后需重启 yamabiko",
        },
    }
}

pub fn draw(f: &mut Frame, a: &mut App) {
    let area = f.area();
    if area.width < 32 || area.height < 8 {
        f.render_widget(Paragraph::new("窗口太小 · 至少 32×8"), area);
        return;
    }
    let [head, tabs, title, body, feedback, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .horizontal_margin(1)
    .areas(area);
    let state = if a.errors.contains_key(&Status) {
        "● 离线".red()
    } else if a.get(Status)["stats"]["secured"] == true {
        "● 已加密".green()
    } else if a.get(Status).is_null() {
        "○ 连接中".yellow()
    } else {
        "○ 未加密".yellow()
    };
    f.render_widget(
        Line::from(vec![
            " TSUBASA ".black().on_cyan().bold(),
            "  ".into(),
            state,
            format!("   ↓ {}/s   ↑ {}/s", bytes(a.rates[0]), bytes(a.rates[1])).into(),
        ]),
        head,
    );
    let compact = tabs.width < 58;
    let labels = TABS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let s = if compact && a.tab != i {
                format!(" {} ", i + 1)
            } else {
                format!(" {} {} ", i + 1, name)
            };
            if i == a.tab {
                s.cyan().bold().underlined()
            } else {
                s.gray()
            }
        })
        .collect::<Vec<_>>();
    f.render_widget(Line::from(labels), tabs);
    a.sync_trace_cache();
    let home_active = a.tab == 0 && !matches!(a.mode, Picker | Policy | Strategy);
    let cached_len = if home_active {
        None
    } else {
        a.cached_rows().map(<[String]>::len)
    };
    let owned_rows = if home_active || cached_len.is_some() {
        Vec::new()
    } else {
        a.rows()
    };
    let n = if home_active {
        a.home_entries().len()
    } else {
        cached_len.unwrap_or(owned_rows.len())
    };
    let i = a.selection(n);
    a.page = body.height as usize;
    let caption = if a.help {
        "快捷键 · 任意键返回".into()
    } else {
        match a.mode {
            Picker => format!(
                "{} › 选择节点    名称 / 传输 / 延迟",
                clean(
                    a.lane
                        .as_deref()
                        .map(crate::groups::label)
                        .unwrap_or("漏网之鱼")
                )
            ),
            Interval => "选择刷新间隔".into(),
            Strategy => format!(
                "{} › 选点策略",
                clean(
                    a.lane
                        .as_deref()
                        .map(crate::groups::label)
                        .unwrap_or("漏网之鱼")
                )
            ),
            Policy => "LAN 模式 · 保存后重启生效".into(),
            Address => "地址分流 › 输入域名或 IPv4".into(),
            Preview => "地址分流 › 已保存规则".into(),
            _ if a.dns_panel => "设置 › 过滤 DNS · 上游与中继".into(),
            _ => match a.tab {
                0 => {
                    let v = a.get(Status);
                    format!(
                        "分流概览   累计 ↓ {}   ↑ {}   {}",
                        bytes(v["stats"]["bytes_down"].as_u64().unwrap_or(0)),
                        bytes(v["stats"]["bytes_up"].as_u64().unwrap_or(0)),
                        clean(v["version"].as_str().unwrap_or(""))
                    )
                }
                1 if a.dns_view => format!(
                    "DNS 决策 · 类型 / 域名 / 动作 / 规则   {}",
                    clean(&a.filter)
                ),
                1 => format!(
                    "协议 / 远端 / 规则线索 / 进程 / 本地   {}",
                    clean(&a.filter)
                ),
                2 if a.events => "网络事件 · WAN / LAN / 网关恢复".into(),
                2 => format!("日志 · {}", LEVELS[a.level]),
                3 => "分流规则 · 应用名仅匹配内核所在网络空间的进程".into(),
                4 => "原生订阅 · 单个来源".into(),
                _ => "客户端设置与内核参数".into(),
            },
        }
    };
    f.render_widget(Paragraph::new(caption).cyan().bold(), title);
    if a.help {
        let info = format!(
            "{}\n1–6 跳页   Tab / Shift+Tab 或 h/l 切页\nj/k 移动    PgUp/PgDn 翻页    g/G 首尾\nr 刷新   q 退出，隧道继续运行\n概览 Enter 选出口，t 探测，Esc 返回\n连接 D 切换 DNS，/ 过滤，Enter 定位规则\n规则 n 新组，s 输入 example.org,组名\n或 keyword/list,值,组名 / geosite,steam,games / geoip,telegram,telegram\n支持 Mihomo 规则行与 Sing-box JSON；日志 v 级别   Provider a，u 更新",
            hints(a)
        );
        f.render_widget(Paragraph::new(info).wrap(Wrap { trim: false }), body);
    } else if let Some(result) = &a.preview {
        let lines = result
            .lines
            .iter()
            .skip(a.pick)
            .map(|line| Line::from(clean(line)));
        f.render_widget(
            Paragraph::new(lines.collect::<Vec<_>>()).wrap(Wrap { trim: true }),
            body,
        );
    } else if a.tab == 0 && !matches!(a.mode, Picker | Policy | Strategy) {
        home_table(f, body, a, i);
    } else if n == 0 {
        let s = if a.pending.contains(&a.source()) {
            "正在读取…"
        } else if a.errors.contains_key(&a.source()) {
            "读取失败，按 r 重试"
        } else if a.tab == 4 {
            "尚未配置订阅，按 a 添加"
        } else if a.mode == Picker {
            "没有可选节点，按 Esc 返回"
        } else {
            "暂无匹配记录"
        };
        f.render_widget(Paragraph::new(s).dark_gray(), body);
    } else {
        let offset = i.saturating_sub(if a.tab == 2 { a.page - 1 } else { a.page / 2 });
        let cached = cached_len.and_then(|_| a.cached_rows());
        let rows: &[String] = cached.unwrap_or(&owned_rows);
        let visible = rows
            .get(offset..)
            .unwrap_or_default()
            .iter()
            .take(body.height as usize);
        let list = List::new(visible.map(|s| clean(s)))
            .highlight_symbol("› ")
            .highlight_style(Style::new().black().on_cyan().bold());
        let mut state = ListState::default()
            .with_selected(i.checked_sub(offset))
            .with_offset(0);
        f.render_stateful_widget(list, body, &mut state);
    }
    let note = if a.help {
        "".into()
    } else if !a.notice.is_empty() {
        clean(&a.notice).yellow()
    } else {
        match a.mode {
            Search => format!("过滤 › {}▏", clean(&a.input)).cyan(),
            Url => format!(
                "订阅地址 › {}▏  {} 字符",
                "•".repeat(a.input.len().min(14)),
                a.input.chars().count()
            )
            .cyan(),
            Confirm => "保存并替换当前订阅？".yellow(),
            Editing(field) => format!("{} › {}▏", field.label(), clean(&a.input)).cyan(),
            Address => format!("地址 › {}▏", clean(&a.input)).cyan(),
            Preview => "".into(),
            Apply => {
                use crate::config::Edit;
                let prompt = match &a.change {
                    Some(Edit::Set(f, s)) => format!("保存 {} = {}？", f.label(), clean(s)),
                    Some(Edit::Remove(f, s)) => format!("删除 {} {}？", f.label(), clean(s)),
                    Some(Edit::Mode(i)) => format!("切换到{}模式？", ["直连", "规则", "全局"][*i]),
                    Some(Edit::ReloadNames | Edit::ReorderGroups(_)) | None => String::new(),
                };
                prompt.yellow()
            }
            _ if a.busy && a.dns_panel => "正在访问宿主机 DNS…".yellow(),
            _ if a.busy => "正在提交…".yellow(),
            _ if a.mode == Picker && a.pending.contains(&Nodes) => "正在探测节点延迟…".yellow(),
            _ => {
                if let Some(err) = a.errors.get(&a.source()).or_else(|| a.errors.get(&Status)) {
                    format!("{err} · r 重试，旧数据仅供参考").red()
                } else if n > 0 {
                    format!("{} / {}", i + 1, n).dark_gray()
                } else {
                    "".into()
                }
            }
        }
    };
    f.render_widget(Line::from(note), feedback);
    let footer = if a.help {
        "任意键返回".into()
    } else if a.dns_panel && a.mode == Main {
        if keys.width < 54 {
            "e 改 d 默认 t 测 c 对比 Esc 返回".into()
        } else {
            hints(a).into()
        }
    } else if keys.width < 54 && a.mode == Main {
        let action = match a.tab {
            0 if a.linux_gateway => "p 查分流 Enter 操作 s 策略",
            0 => "p 查分流 Enter 操作 t 测速",
            1 => "Enter 定位 D DNS / 过滤",
            2 if a.linux_gateway => "w 网络事件 v 级别",
            2 => "v 级别 ↑↓ 回看",
            3 => "p 查分流 n 组 s 规则 a 网段",
            4 => "a 添加  u 更新",
            _ if a.linux_gateway => "Enter 修改 D 过滤DNS",
            _ => "Enter 修改",
        };
        format!("{action}  ? 帮助  q 退")
    } else if keys.width < 54 && a.mode == Preview {
        if a.preview.as_ref().is_some_and(|p| p.row.is_some()) {
            "Enter 定位 e 改 ↑↓ Esc 返回".into()
        } else {
            "e 改地址 ↑↓ Esc 返回".into()
        }
    } else if a.mode == Main {
        format!("{}   r 刷新   ? 帮助   q 退出", hints(a))
    } else {
        hints(a).to_owned()
    };
    f.render_widget(Paragraph::new(footer).bold(), keys);
}
