//! Tool-page rendering for the converter.

use bmcbl_plugin_api::prelude::*;
use bmcbl_plugin_api::{Container, TextNode, TextSizeToken};

use worldport_protocol::{ReportSummary, WorldInfo};

use super::{CONTENT, Native, PAGE_ID, State};

pub(super) fn render(state: &State, page_id: &str) -> ViewTree {
    let mut page = stack().gap(16);
    if page_id != PAGE_ID {
        return page.finish();
    }
    page = if !state.native_ready() {
        page.child(bmcbl_plugin_api::form_group("转换组件", [native_setup(state).into()]))
    } else if state.running {
        page.child(bmcbl_plugin_api::form_group("转换进度", [progress_panel(state)]))
    } else {
        page.child(bmcbl_plugin_api::form_group("存档转换", [paths(state).into()]))
            .child(bmcbl_plugin_api::form_group("转换选项", [options(state).into()]))
    };
    if let Some(problem) = &state.problem {
        page = page.child(text(problem, ThemeToken::Danger, true, true));
    } else if let Some(note) = &state.message
        && !state.running
    {
        page = page.child(detail(note));
    }
    if let Some(report) = &state.report {
        page = page
            .child(ViewNode::Separator)
            .child(report_panel(state, report));
    }
    if !state.log.is_empty() {
        let label = if state.show_log {
            "收起日志"
        } else {
            "查看日志"
        };
        page = page.child(View::secondary_button(label, "show-log"));
        if state.show_log {
            for line in state.log.iter().rev().take(6) {
                page = page.child(detail(line));
            }
        }
    }
    page.finish()
}

fn paths(state: &State) -> Container {
    let java = state.java_target();
    let mut output_actions = row()
        .child(View::secondary_button("选择目录…", "browse-target"))
        .child(View::secondary_button("导出 ZIP…", "browse-zip"));
    if !java {
        output_actions = output_actions.child(View::secondary_button("导出 MCWORLD…", "browse-mcworld"));
    }
    let mut body = stack()
        .child(heading("源存档"))
        .child(row().full_width()
            .child(View::input(&state.source, "世界文件夹或 level.dat", "source-input"))
            .child(View::secondary_button("浏览…", "browse-source")))
        .child(heading("保存到"))
        .child(View::input(&state.target, "选择新的输出目录或文件", "target-input"))
        .child(output_actions);
    body = if state.detecting {
        body.child(detail("正在读取存档信息…"))
    } else if let Some(info) = &state.info {
        body.child(world_summary(info))
    } else if let Some(error) = &state.detect_error {
        body.child(
            row()
                .full_width()
                .child(text(error, ThemeToken::Danger, false, true))
                .child(View::secondary_button("重试", "detect")),
        )
    } else {
        body.child(detail("选择存档后会自动识别游戏版本。"))
    };
    body = body.child(
        row()
            .full_width()
            .child(View::select(
                "转换方向",
                "direction",
                [
                    option("自动转为另一版本", ""),
                    option("转为 Java 版", "java"),
                    option("转为基岩版", "bedrock"),
                ],
                Some(&state.direction),
            ))
            .child(View::select(
                "目标版本",
                "version",
                version_options(java),
                Some(&state.version),
            )),
    );
    let mut actions = row().full_width().child(detail(if java {
        "请选择空目录或新建 ZIP 文件。"
    } else {
        "请选择空目录或新建 ZIP、MCWORLD 文件。方块状态按基岩版 1.26.60 写入。"
    }));
    if state.can_start() {
        actions = actions.child(View::button("开始转换", "start"));
    }
    body.child(actions)
}

fn options(state: &State) -> Container {
    let mut features = state.features;
    if !state.show_advanced {
        return stack().child(detail("默认转换地形、实体、玩家和地图等内容。"))
            .child(View::secondary_button("调整转换内容与性能", "advanced"));
    }
    let mut body = stack();
    // Three flexible columns need one wrapper each; nine single-control
    // wrappers inflate the host layout and the Wasm response.
    let mut grid = row().full_width();
    for offset in 0..3 {
        let mut column = stack();
        for &(id, label, field) in CONTENT.iter().skip(offset).step_by(3) {
            column = column.child(View::checkbox(label, *field(&mut features), id));
        }
        grid = grid.child(column);
    }
    body = body.child(grid);
    body = body.child(View::secondary_button(
        if state.show_advanced {
            "收起高级选项"
        } else {
            "高级选项"
        },
        "advanced",
    ));
    if state.show_advanced {
        body = body
            .child(detail(
                "种子与规则来自 level.dat。计划刻包含事件，村庄兴趣点包括床、工作站和集合点。",
            ))
            .child(View::select(
                "并行线程",
                "jobs",
                [
                    option("自动（全部核心）", "0"),
                    option("1", "1"),
                    option("2", "2"),
                    option("4", "4"),
                    option("8", "8"),
                    option("16", "16"),
                ],
                Some(state.jobs.to_string()),
            ))
            .child(View::select(
                "压缩级别",
                "compression",
                [
                    option("1（最快）", "1"),
                    option("3", "3"),
                    option("6（默认）", "6"),
                    option("9（最小）", "9"),
                ],
                Some(state.compression.to_string()),
            ));
    }
    body
}

fn version_options(java_target: bool) -> Vec<SelectOption> {
    if java_target {
        vec![
            option("默认（最新支持版本）", ""),
            option("1.20.6", "1.20.6"),
            option("1.21.4", "1.21.4"),
            option("1.21.8", "1.21.8"),
            option("26.1", "26.1"),
            option("26.2", "26.2"),
            option("26.3", "26.3"),
            option("26.4", "26.4"),
        ]
    } else {
        vec![option("默认（1.26.60）", "")]
    }
}

/// Compact list item: original world icon, display name and actual edition/version.
fn world_summary(info: &WorldInfo) -> View {
    let edition = if info.edition == "java" {
        "Java 版"
    } else {
        "基岩版"
    };
    // An empty source uses the same fixed thumbnail slot as a real icon.
    let icon = View::node(image_options(
        // Old native modules may still return a large PNG. Keep the page
        // usable even when the optional preview exceeds legacy host limits.
        if info.map_preview.len() <= 8192 {
            info.map_preview.clone()
        } else {
            String::new()
        },
        "世界图标",
        ImageOptions::new()
            .height(40)
            .min_height(40)
            .max_height(40)
            .aspect_ratio(1, 1)
            .corner_radius(6)
            .fallback("世界")
            .fit(ImageFit::Cover),
    ));
    // This is inline metadata inside the source panel, not another card.
    // Container::new defaults to 24 px padding; explicitly clear it on the
    // text column so it cannot inflate the row by another 48 px.
    row()
        .full_width()
        .gap(10)
        .padding(0)
        .child(icon)
        .child(
            View::column()
                .full_width()
                .padding(0)
                .gap(2)
                .align(Align::Start)
                .child(text(
                    info.level_name.clone(),
                    ThemeToken::PrimaryText,
                    true,
                    true,
                ))
                .child(View::node(ViewNode::Text(TextNode {
                    text: bounded_text(format!("{edition} · {}", info.version)),
                    style: ViewStyle {
                        color: Some(ThemeToken::SecondaryText),
                        text_size: TextSizeToken::Small,
                        full_width: true,
                        ..default_style()
                    },
                }))),
        )
        .finish_view()
}

fn progress_panel(state: &State) -> View {
    let stage = stage_label(&state.stage);
    let total = (state.total > 0).then_some(state.total);
    let action = if state.message.as_deref() == Some("正在取消…") {
        detail("正在取消…")
    } else {
        View::secondary_button("取消转换", "cancel")
    };
    let mut body = stack().child(row().full_width().child(heading("正在转换")).child(action));
    let mut bar = progress(
        if let Some(total) = total {
            format!("{stage} · {} / {total}", state.done)
        } else {
            stage.to_string()
        },
        state.done,
        total,
    );
    if let ViewNode::Progress(node) = &mut bar {
        node.style.full_width = true;
    }
    body = body.child(View::node(bar));
    if let Some(total) = total {
        let percent = (u128::from(state.done) * 100 / u128::from(total)).min(100);
        body = body.child(text(format!("{percent}%"), ThemeToken::Accent, true, false));
    }
    let mut facts = Vec::new();
    if state.stage == "terrain"
        && let Some(rate) = state.stage_rate
    {
        facts.push(format!("{rate:.0} 区块/秒"));
    }
    facts.push(format!("已用 {}", duration_text(state.elapsed_ms)));
    if state.eta_ms > 0 {
        facts.push(format!("本阶段预计剩余 {}", duration_text(state.eta_ms)));
    }
    body.child(detail(facts.join(" · ")))
        .child(detail("转换期间可以离开本页，任务会继续。"))
        .finish_view()
}

/// Renders milliseconds the way a person reads them.
fn duration_text(ms: u64) -> String {
    if ms > 0 && ms < 1000 {
        return "不到 1 秒".into();
    }
    let seconds = ms / 1000;
    if seconds < 60 {
        format!("{seconds} 秒")
    } else if seconds < 3600 {
        format!("{} 分 {} 秒", seconds / 60, seconds % 60)
    } else {
        format!("{} 小时 {} 分", seconds / 3600, (seconds % 3600) / 60)
    }
}

/// User-facing name for a stage id.
fn stage_label(stage: &str) -> &str {
    match stage {
        "terrain" => "转换区块",
        "chunk-index" => "读取区块索引",
        "structures" => "转换结构",
        "poi" => "转换村庄兴趣点",
        "maps" => "转换地图",
        "players" => "转换玩家",
        "level.dat" => "写入世界设置",
        "finalize" => "收尾",
        "archive" => "打包输出存档",
        "start" => "启动",
        "create-world" => "创建目标存档",
        "village-interests" => "转换村庄兴趣点",
        "" => "准备中",
        other => other,
    }
}

fn report_panel(state: &State, report: &ReportSummary) -> View {
    let mut body = stack().child(
        row()
            .full_width()
            .child(heading("上次转换结果"))
            .child(View::secondary_button("打开输出位置", "open-output")),
    );
    body = body.child(detail(format!(
        "{} → {} · 用时 {:.1} 秒 · 区块 {} · 方块 {}",
        report.source_version,
        report.target_version,
        report.elapsed_ms as f64 / 1000.0,
        report.chunks,
        report.blocks
    )));
    body = body.child(detail(format!(
        "实体 {} · 方块实体 {} · 玩家 {} · 地图 {}",
        report.entities, report.block_entities, report.players, report.maps
    )));
    if report.clean {
        body = body.child(text("没有需要丢弃的数据", ThemeToken::Accent, false, true));
    } else if !state.warnings.is_empty() {
        let mut rows = body;
        for warning in state.warnings.iter().take(5) {
            rows = rows.child(detail(format!(
                "· {}（{}×）：{}",
                warning.code, warning.count, warning.message
            )));
        }
        body = rows;
        if state.warnings.len() > 5 {
            body = body.child(detail(format!(
                "另有 {} 条警告未在此处展开",
                state.warnings.len() - 5
            )));
        }
    }
    body.finish_view()
}

fn native_setup(state: &State) -> Container {
    let mut body = stack();
    let status = match state.native {
        Native::Missing => {
            body = body
                .child(detail(
                    "转换在本机完成。首次使用时，请在 BMCBL 中校验并授权安装。",
                ))
                .child(
                    row()
                        .child(View::button(
                            if state.problem.is_some() {
                                "重新安装"
                            } else {
                                "下载并安装"
                            },
                            "install-native",
                        ))
                        .child(View::secondary_button(
                            if state.show_advanced {
                                "收起"
                            } else {
                                "已有组件"
                            },
                            "advanced",
                        )),
                );
            if state.show_advanced {
                body = body
                    .child(detail("只加载已在 BMCBL 中授权的组件，留空恢复内置摘要。"))
                    .child(
                        row()
                            .full_width()
                            .child(View::input(
                                &state.digest_input,
                                "SHA-256（64 位十六进制）",
                                "digest-input",
                            ))
                            .child(View::secondary_button("保存并加载", "save-digest")),
                    );
            }
            return body;
        }
        Native::Installing { .. } => "正在校验组件，请在 BMCBL 中确认安装…",
        Native::Loading(_) | Native::Creating(..) => "正在加载已授权的组件…",
        Native::Downloading { .. } => "正在下载组件…",
        _ => "正在检查组件…",
    };
    body.child(detail(status))
}

fn stack() -> Container {
    View::column().full_width().padding(0).gap(12)
}

fn row() -> Container {
    View::row().padding(0).gap(8).align(Align::Center)
}

fn heading(label: &str) -> View {
    text(label, ThemeToken::PrimaryText, true, true)
}

fn detail(value: impl Into<String>) -> View {
    text(value, ThemeToken::SecondaryText, false, true)
}

fn text(value: impl Into<String>, color: ThemeToken, emphasis: bool, full_width: bool) -> View {
    View::node(ViewNode::Text(TextNode {
        text: bounded_text(value.into()),
        style: ViewStyle {
            color: Some(color),
            emphasis,
            full_width,
            ..default_style()
        },
    }))
}

// Bound diagnostic and world-provided text without splitting UTF-8.
fn bounded_text(mut value: String) -> String {
    const MAX_BYTES: usize = 8192;
    if value.len() > MAX_BYTES {
        let mut end = MAX_BYTES - '…'.len_utf8();
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
        value.push('…');
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_summary_is_a_flat_compact_row() {
        let info = WorldInfo {
            level_name: "Bedrock level".into(),
            edition: "bedrock".into(),
            version: "1.26.60.5".into(),
            ..WorldInfo::default()
        };
        let tree = world_summary(&info).finish();
        let ViewNode::Container(row) = &tree.nodes[tree.root as usize] else {
            panic!("expected summary row");
        };
        assert_eq!(row.style.padding, 0);
        assert_eq!(row.style.background, None);
        assert_eq!(row.children.len(), 2);
        let ViewNode::Image(icon) = &tree.nodes[row.children[0] as usize] else {
            panic!("expected thumbnail");
        };
        assert_eq!(icon.height, Some(40));
        assert_eq!(icon.min_height, Some(40));
        assert_eq!(icon.max_height, Some(40));
        let ViewNode::Container(metadata) = &tree.nodes[row.children[1] as usize] else {
            panic!("expected metadata column");
        };
        assert_eq!(metadata.style.padding, 0);
        assert_eq!(metadata.style.gap, 2);
        assert_eq!(metadata.children.len(), 2);
    }
}
