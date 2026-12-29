//! Tool-page rendering for the converter.

use bmcbl_plugin_api::prelude::*;
use bmcbl_plugin_api::{
    Container, LayoutDirection, PathPicker, SelectNode, TextNode, TextSizeToken,
};
use bmcbl_plugin_api::{NativeComponentPanel, NativeComponentStatus};

use worldport_protocol::{Difficulty, GameMode, ReportSummary, WorldInfo, WorldSettings};

use super::{
    CANCEL_PAGE_ID, CONTENT, Interrupted, LOG_PAGE_ID, LOG_PAGE_SIZE, Native, OPTIONS_PAGE_ID,
    PAGE_ID, RULES_PAGE_ID, State, WARNING_PAGE_SIZE, WARNINGS_PAGE_ID,
};

pub(super) fn render(state: &State, page_id: &str) -> ViewTree {
    match page_id {
        OPTIONS_PAGE_ID => {
            return if state.running {
                stack()
                    .child(detail("正在转换，当前选项不可修改。"))
                    .finish()
            } else {
                advanced_options(state).finish()
            };
        }
        RULES_PAGE_ID => return world_settings_modal(state).finish(),
        LOG_PAGE_ID => return logs_modal(state).finish(),
        WARNINGS_PAGE_ID => return warnings_modal(state).finish(),
        CANCEL_PAGE_ID => return cancel_modal(state).finish(),
        PAGE_ID => {}
        _ => return stack().finish(),
    }
    // A task owns the page until acknowledged. A long report must never
    // accumulate underneath the form or push the next action offscreen.
    if let Some(report) = &state.report {
        return report_panel(state, report).finish();
    }
    if let Some(outcome) = state.interrupted {
        return interrupted_panel(state, outcome).finish();
    }
    if !state.native_ready() {
        return native_setup(state).finish();
    }
    if state.running {
        return progress_panel(state).finish();
    }
    let mut page = workspace(state);
    if let Some(problem) = &state.problem {
        page = page.child(text(short_detail(problem), ThemeToken::Danger, false, true));
        if !state.log.is_empty() {
            page = page.child(row().child(View::secondary_button("查看日志", "show-log")));
        }
    }
    page.finish()
}

/// The conversion workspace keeps source → destination → export in reading order.
/// The source identity is part of the form, and the conversion action follows it.
fn workspace(state: &State) -> Container {
    let java = state.java_target();
    let source = match state.info.as_ref().map(|info| info.edition.as_str()) {
        Some("java") => "Java 版",
        Some(_) => "基岩版",
        None => "源世界",
    };
    let destination = if state.info.is_none() && state.direction.is_empty() {
        "自动识别"
    } else if java {
        "Java 版"
    } else {
        "基岩版"
    };
    let status = if state.detect_error.is_some() {
        "无法识别"
    } else if state.detecting {
        "识别中"
    } else if state.info.is_some() {
        "已识别"
    } else {
        "等待选择"
    };
    let mut source_row = stack()
        .gap(8)
        .child(
            row()
                .full_width()
                .child(heading("源存档"))
                .child(View::badge_styled(
                    status,
                    ViewStyle {
                        color: Some(if state.detect_error.is_some() {
                            ThemeToken::Danger
                        } else if state.info.is_some() {
                            ThemeToken::Accent
                        } else {
                            ThemeToken::SecondaryText
                        }),
                        text_size: TextSizeToken::Small,
                        ..default_style()
                    },
                )),
        )
        .child(View::path_picker(
            &state.source,
            "选择或粘贴世界文件夹 / level.dat",
            "source-input",
            PathPicker::folder("世界文件夹…").with_alternative(PathPicker::open_file(
                "level.dat…",
                "Minecraft 世界元数据",
                &["dat"],
            )),
        ));
    if let Some(info) = &state.info {
        source_row = source_row.child(world_summary(info));
    } else if let Some(error) = &state.detect_error {
        source_row = source_row.child(
            row()
                .full_width()
                .child(text(error, ThemeToken::Danger, false, true))
                .child(View::secondary_button("重试", "detect")),
        );
    } else if state.detecting {
        source_row = source_row.child(detail("正在读取存档…"));
    }
    let target_row = preference_row(
        "转换方向",
        "默认转换为另一版本，也可以手动指定。",
        select_control(
            "direction",
            [
                option("自动转为另一版本", ""),
                option("Java 版", "java"),
                option("基岩版", "bedrock"),
            ],
            &state.direction,
        ),
    );
    let version_row = preference_row(
        "目标版本",
        if java {
            "跨版本不保证无损：降级可能替换或跳过内容，升级不会补齐源存档缺失的数据。"
        } else {
            "写入 1.26.60 格式；降级可能替换或跳过内容，升级不会补齐缺失数据。"
        },
        select_control("version", version_options(java), &state.version),
    );
    let mut picker = PathPicker::folder("文件夹…").with_alternative(PathPicker::save_file(
        "ZIP…",
        "ZIP 压缩包",
        &["zip"],
        "world.zip",
    ));
    if !java {
        picker = picker.with_alternative(PathPicker::save_file(
            "MCWORLD…",
            "Minecraft 基岩版地图包",
            &["mcworld"],
            "world.mcworld",
        ));
    }
    let issue = state.output_issue();
    if let Some((_, problem)) = issue {
        picker = picker.error(problem);
    }
    let output_row = stack()
        .gap(8)
        .child(heading("保存位置"))
        .child(View::path_picker(
            &state.target,
            "选择或粘贴新的存档路径",
            "target-input",
            picker,
        ));
    let enabled_count = CONTENT
        .iter()
        .filter(|(_, _, field)| *field(&mut state.features.clone()))
        .count();
    let option_summary = format!(
        "转换 {}/{} 类内容 · 线程：{} · 压缩等级 {}",
        enabled_count,
        CONTENT.len(),
        if state.jobs == 0 {
            "自动".into()
        } else {
            state.jobs.to_string()
        },
        state.compression
    );
    // One settings group keeps the setup page short. The modal contains
    // the complete controls; this row previews the effective choices.
    let settings_row = row()
        .full_width()
        .gap(8)
        .child(
            stack()
                .gap(3)
                .child(heading("转换设置"))
                .child(detail(format!(
                    "{} · {}",
                    settings_summary(state),
                    option_summary
                ))),
        )
        .child(View::secondary_button("游戏规则…", "world-settings"))
        .child(View::secondary_button("转换选项…", "customize"))
        .finish_view();
    let ready = state.can_start() && issue.is_none();
    let guidance = if state.rule_issue().is_some() {
        "请修正世界设置中的无效规则。"
    } else if issue.is_some() {
        "请修正保存位置。"
    } else if ready {
        "已准备就绪 · 新存档单独保存，不覆盖源世界。"
    } else if state.detecting {
        "正在识别源世界…"
    } else if state.info.is_none() {
        "第 1 步：选择源世界，自动识别存档，不修改原世界。"
    } else {
        "第 2 步：选择新的保存位置。"
    };
    let mut toolbar = row().full_width().gap(14).child(
        stack()
            .gap(3)
            .child(View::title(format!("{source} → {destination}")))
            .child(detail(guidance)),
    );
    if ready {
        toolbar = toolbar.child(View::button("开始转换", "start"));
    }
    stack().gap(14).child(toolbar).child(preference_surface([
        source_row.finish_view(),
        target_row,
        version_row,
        output_row.finish_view(),
        settings_row,
    ]))
}
// The body uses the same full-width inset preference surface and separator
// rhythm as the launcher's Settings and Diagnostics rows.
fn preference_surface(rows: impl IntoIterator<Item = View>) -> View {
    let mut surface = stack().gap(0).background(ThemeToken::Surface);
    for (i, item) in rows.into_iter().enumerate() {
        if i > 0 {
            surface = surface.child(ViewNode::Separator);
        }
        surface = surface.child(stack().gap(0).padding(10).child(item));
    }
    surface.finish_view()
}

fn preference_row(label: &str, summary: &str, control: View) -> View {
    row()
        .full_width()
        .gap(14)
        .child(stack().gap(3).child(heading(label)).child(detail(summary)))
        .child(control)
        .finish_view()
}

fn select_control(
    action: &str,
    values: impl IntoIterator<Item = SelectOption>,
    selected: &str,
) -> View {
    // Inline compact trigger; the label is supplied by the adjacent preference.
    View::node(ViewNode::Select(SelectNode {
        label: String::new(),
        action_id: action.into(),
        options: values.into_iter().collect(),
        selected: Some(selected.to_owned()),
        style: ViewStyle {
            gap: 0,
            direction: LayoutDirection::Row,
            align: Align::Center,
            ..default_style()
        },
    }))
}

fn advanced_options(state: &State) -> Container {
    let mut features = state.features;
    let mut content = Vec::new();
    for pair in CONTENT.chunks(2) {
        let mut line = row().full_width().gap(16);
        for &(id, label, field) in pair {
            line = line.child(
                stack()
                    .gap(0)
                    .child(View::toggle(label, *field(&mut features), id)),
            );
        }
        if pair.len() == 1 {
            line = line.child(stack().gap(0));
        }
        content.push(line.finish_view());
    }
    let tuning = [
        preference_row(
            "并行线程",
            "默认自动使用全部核心。",
            select_control(
                "jobs",
                [
                    option("自动（全部核心）", "0"),
                    option("1", "1"),
                    option("2", "2"),
                    option("4", "4"),
                    option("8", "8"),
                    option("16", "16"),
                ],
                &state.jobs.to_string(),
            ),
        ),
        preference_row(
            "压缩级别",
            "平衡速度与磁盘占用。",
            select_control(
                "compression",
                [
                    option("1（最快）", "1"),
                    option("3", "3"),
                    option("6（默认）", "6"),
                    option("9（最小）", "9"),
                ],
                &state.compression.to_string(),
            ),
        ),
    ];
    stack()
        .gap(12)
        .child(detail("这里的选项会应用于下一次转换，源世界不受影响。"))
        .child(heading("转换内容"))
        .child(preference_surface(content))
        .child(heading("性能"))
        .child(preference_surface(tuning))
}
fn mode_label(value: Option<GameMode>) -> &'static str {
    match value {
        Some(GameMode::Survival) => "生存",
        Some(GameMode::Creative) => "创造",
        Some(GameMode::Adventure) => "冒险",
        Some(GameMode::Spectator) => "旁观",
        None => "模式未记录",
    }
}

fn difficulty_label(value: Option<Difficulty>) -> &'static str {
    match value {
        Some(Difficulty::Peaceful) => "和平",
        Some(Difficulty::Easy) => "简单",
        Some(Difficulty::Normal) => "普通",
        Some(Difficulty::Hard) => "困难",
        None => "难度未记录",
    }
}

fn mode_value(value: Option<GameMode>) -> &'static str {
    match value {
        Some(GameMode::Survival) => "survival",
        Some(GameMode::Creative) => "creative",
        Some(GameMode::Adventure) => "adventure",
        Some(GameMode::Spectator) => "spectator",
        None => "",
    }
}

fn difficulty_value(value: Option<Difficulty>) -> &'static str {
    match value {
        Some(Difficulty::Peaceful) => "peaceful",
        Some(Difficulty::Easy) => "easy",
        Some(Difficulty::Normal) => "normal",
        Some(Difficulty::Hard) => "hard",
        None => "",
    }
}

fn bool_value(value: Option<bool>) -> &'static str {
    match value {
        None => "",
        Some(true) => "true",
        Some(false) => "false",
    }
}

fn source_bool(value: Option<bool>) -> &'static str {
    match value {
        None => "未记录",
        Some(true) => "开启",
        Some(false) => "关闭",
    }
}

fn settings_summary(state: &State) -> String {
    if !state.features.level_dat {
        return "未启用世界设置转换，覆盖规则不会应用。".into();
    }
    if let Some(issue) = state.rule_issue() {
        return issue.into();
    }
    let source = state
        .info
        .as_ref()
        .map_or(WorldSettings::default(), |info| info.settings);
    let settings = state.settings;
    if state.info.is_none() && settings == WorldSettings::default() {
        return "默认保留来源的模式、难度与规则。".into();
    }
    let count = [
        settings.game_mode.is_some(),
        settings.difficulty.is_some(),
        settings.keep_inventory.is_some(),
        settings.mob_griefing.is_some(),
        settings.mob_spawning.is_some(),
        settings.daylight_cycle.is_some(),
        settings.weather_cycle.is_some(),
        settings.spawn_radius.is_some(),
    ]
    .into_iter()
    .filter(|set| *set)
    .count();
    let status = if count > 0 {
        format!("覆盖 {count} 项")
    } else {
        "保留来源".into()
    };
    format!(
        "{} · {} · {}",
        if state.info.as_ref().is_some_and(|info| info.hardcore) {
            "极限"
        } else {
            mode_label(settings.game_mode.or(source.game_mode))
        },
        difficulty_label(settings.difficulty.or(source.difficulty)),
        status
    )
}

fn world_settings_modal(state: &State) -> Container {
    if state.running {
        return stack().child(detail("正在转换，本次世界设置无法修改。"));
    }
    if !state.features.level_dat {
        return stack()
            .gap(12)
            .child(heading("世界设置转换未启用"))
            .child(detail(
                "请在转换选项中启用「种子与规则」后再设置。当前不会覆盖任何世界设置。",
            ));
    }

    let source = state
        .info
        .as_ref()
        .map_or(WorldSettings::default(), |info| info.settings);
    let settings = state.settings;
    let hardcore = state.info.as_ref().is_some_and(|info| info.hardcore);
    let mut mode_choices = vec![option("保留来源", ""), option("生存", "survival")];
    let mut difficulty_choices = vec![option("保留来源", ""), option("困难", "hard")];
    if !hardcore {
        mode_choices.extend([
            option("创造", "creative"),
            option("冒险", "adventure"),
            option("旁观", "spectator"),
        ]);
        difficulty_choices = vec![
            option("保留来源", ""),
            option("和平", "peaceful"),
            option("简单", "easy"),
            option("普通", "normal"),
            option("困难", "hard"),
        ];
    } else {
        // A previous override may be retained when switching source worlds.
        // Keep its selected label visible rather than silently selecting an
        // allowed value. The validation message and reset provide recovery.
        if let Some(mode) = settings
            .game_mode
            .filter(|mode| *mode != GameMode::Survival)
        {
            mode_choices.push(option(
                format!("{}（不兼容）", mode_label(Some(mode))),
                mode_value(Some(mode)),
            ));
        }
        if let Some(difficulty) = settings
            .difficulty
            .filter(|difficulty| *difficulty != Difficulty::Hard)
        {
            difficulty_choices.push(option(
                format!("{}（不兼容）", difficulty_label(Some(difficulty))),
                difficulty_value(Some(difficulty)),
            ));
        }
    }
    let mode = preference_row(
        "默认游戏模式",
        &format!(
            "来源：{}。不修改已存在玩家的游戏模式。",
            if hardcore {
                "极限（生存）"
            } else {
                mode_label(source.game_mode)
            }
        ),
        select_control(
            "rule-gamemode",
            mode_choices,
            mode_value(settings.game_mode),
        ),
    );
    let difficulty = preference_row(
        "游戏难度",
        &format!(
            "来源：{}{}",
            difficulty_label(source.difficulty),
            if hardcore {
                "（极限模式须为困难）"
            } else {
                ""
            }
        ),
        select_control(
            "rule-difficulty",
            difficulty_choices,
            difficulty_value(settings.difficulty),
        ),
    );

    let bool_rule = |label: &str, id: &str, original: Option<bool>, next: Option<bool>| {
        preference_row(
            label,
            &format!("来源：{}", source_bool(original)),
            select_control(
                id,
                [
                    option("保留来源", ""),
                    option("开启", "true"),
                    option("关闭", "false"),
                ],
                bool_value(next),
            ),
        )
    };
    let radius_source = source
        .spawn_radius
        .map_or("未记录".into(), |radius| radius.to_string());
    let mut radius_row = stack()
        .gap(6)
        .child(heading("出生点半径"))
        .child(detail(format!(
            "来源：{radius_source}。{}。留空保留来源，单位为方块。",
            if state.java_target() {
                "Java 版允许非负整数"
            } else {
                "基岩版允许 0–128"
            }
        )))
        .child(View::input(
            &state.spawn_radius_input,
            "保留来源（输入非负整数以覆盖）",
            "rule-spawn-radius",
        ));
    if let Some(issue) = state.radius_issue() {
        radius_row = radius_row.child(text(issue, ThemeToken::Danger, false, true));
    }
    let mut root = stack()
        .gap(12)
        .child(
            row()
                .full_width()
                .child(
                    stack()
                        .gap(3)
                        .child(heading("仅修改新存档"))
                        .child(detail("默认保留来源。修改立即应用于下一次转换。")),
                )
                .child(View::secondary_button(
                    "恢复保留来源",
                    "world-settings-reset",
                )),
        )
        .child(preference_surface([mode, difficulty]));
    if hardcore {
        root = root.child(detail("极限模式会保留，只能选择生存与困难。"));
        if let Some(issue) = state
            .rule_issue()
            .filter(|issue| issue.contains("极限模式"))
        {
            root = root.child(text(issue, ThemeToken::Danger, false, true));
        }
    }
    root.child(heading("世界规则"))
        .child(preference_surface([
            bool_rule("死亡不掉落", "rule-keep-inventory", source.keep_inventory, settings.keep_inventory),
            bool_rule("生物破坏方块", "rule-mob-griefing", source.mob_griefing, settings.mob_griefing),
            bool_rule("生物生成", "rule-mob-spawning", source.mob_spawning, settings.mob_spawning),
            bool_rule("昼夜循环", "rule-daylight-cycle", source.daylight_cycle, settings.daylight_cycle),
            bool_rule("天气循环", "rule-weather-cycle", source.weather_cycle, settings.weather_cycle),
            radius_row.finish_view(),
        ]))
        .child(detail("仅展示两种版本均支持的可覆盖规则。其余兼容规则尝试保留；目标版本不支持的内容会记录在转换警告里。"))
}

fn version_options(java_target: bool) -> Vec<SelectOption> {
    if java_target {
        vec![
            option("默认（Java 26.4）", ""),
            option("1.20.6", "1.20.6"),
            option("1.21.4", "1.21.4"),
            option("1.21.8", "1.21.8"),
            option("1.21.9", "1.21.9"),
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
                    text: bounded_text(format!(
                        "{edition} · {} · {} · {}",
                        info.version,
                        if info.hardcore {
                            "极限"
                        } else {
                            mode_label(info.settings.game_mode)
                        },
                        difficulty_label(info.settings.difficulty)
                    )),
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
    let cancelling = state.cancel_requested;
    let action = if cancelling {
        disabled_command("正在取消…", "cancel")
    } else {
        View::secondary_button("取消转换", "cancel")
    };
    let title = if cancelling {
        "正在取消转换"
    } else {
        "正在转换世界"
    };
    let subtitle = state.info.as_ref().map_or_else(
        || "转换期间可以离开本页，任务会继续。".to_owned(),
        |info| {
            format!(
                "{} · {} → {}",
                info.level_name,
                info.version,
                target_version_label(state)
            )
        },
    );
    let toolbar = row()
        .full_width()
        .gap(10)
        .child(
            stack()
                .gap(3)
                .child(View::title(title))
                .child(detail(subtitle)),
        )
        .child(View::secondary_button("日志", "show-log"))
        .child(action);

    // The wire protocol supplies item counts for the *current* stage.
    // A terrain count is processed chunks, not the number already persisted;
    // an archive count is bytes. Never label a stage ratio as overall progress.
    let valid_total = (state.total > 0).then_some(state.total);
    let measurement = if let Some(total) = valid_total {
        let percent = (u128::from(state.done) * 100 / u128::from(total)).min(100);
        let amounts = stage_counts(&state.stage, state.done, total);
        Some((amounts, percent))
    } else {
        None
    };
    let stage_panel = if let Some((amounts, percent)) = measurement {
        let mut bar = progress(format!("{amounts}"), state.done, valid_total);
        if let ViewNode::Progress(node) = &mut bar {
            node.style.full_width = true;
            node.style.text_size = TextSizeToken::Small;
            node.style.color = Some(ThemeToken::SecondaryText);
        }
        stack()
            .gap(8)
            .child(row().full_width().child(heading(stage)).child(text(
                format!("{percent}%"),
                ThemeToken::PrimaryText,
                true,
                false,
            )))
            .child(View::node(bar))
    } else {
        // An empty zero-percent track would falsely imply we know the amount
        // of work. State is explicit even when no denominator is reported.
        stack()
            .gap(8)
            .child(
                row()
                    .full_width()
                    .child(heading(stage))
                    .child(detail_badge("进行中", ThemeToken::Accent)),
            )
            .child(detail("正在处理，本阶段暂无法估算剩余工作量。"))
    };
    let speed = if state.stage == "terrain" {
        state
            .stage_rate
            .filter(|rate| rate.is_finite() && *rate > 0.0)
            .map_or_else(|| "—".into(), |rate| format!("{:.0} 区块/秒", rate))
    } else {
        "—".into()
    };
    let eta = if state.eta_ms > 0 && state.total > state.done {
        duration_text(state.eta_ms)
    } else {
        "—".into()
    };
    let metrics = row()
        .full_width()
        .gap(12)
        .child(metric("已用时间", duration_text(state.elapsed_ms)))
        .child(metric("当前速度", speed))
        .child(metric("本阶段剩余", eta));

    let mut body = stack()
        .gap(14)
        .child(toolbar)
        .child(preference_surface([
            stage_panel.finish_view(),
            metrics.finish_view(),
        ]))
        .child(detail(if cancelling {
            "已请求停止；等待转换引擎安全结束。"
        } else {
            "可以返回工具箱，转换会继续。百分比仅表示当前阶段，不是整个任务。"
        }));

    // A compact activity list shows real, previously observed stages, not a
    // fabricated per-thread animation. The selected worker limit is labelled
    // as a preference, not a measurement of active worker threads.
    let mut phases = stack().gap(0).background(ThemeToken::Surface);
    let shown = state.phases.len().min(3);
    for item in state.phases.iter().rev().take(shown).rev() {
        phases = phases
            .child(
                stack()
                    .padding(10)
                    .gap(0)
                    .child(
                        row()
                            .full_width()
                            .gap(8)
                            .child(heading(stage_label(&item.stage)))
                            .child(if item.total > 0 {
                                detail_badge(
                                    &stage_counts(&item.stage, item.done, item.total),
                                    ThemeToken::SecondaryText,
                                )
                            } else {
                                detail_badge("已结束", ThemeToken::SecondaryText)
                            }),
                    )
                    .finish_view(),
            )
            .child(ViewNode::Separator);
    }
    phases = phases.child(stack().padding(10).gap(0).child(
        row().full_width().child(heading(stage)).child(detail_badge(
            if cancelling {
                "等待结束"
            } else {
                "进行中"
            },
            ThemeToken::Accent,
        )),
    ));
    body = body
        .child(
            row()
                .full_width()
                .child(heading("处理阶段"))
                .child(detail_badge(
                    &state.workers.map_or_else(
                        || format!("线程配置 · {}", thread_label(state.jobs)),
                        |(active, total)| format!("活跃转换线程 {active}/{total} · 最近采样"),
                    ),
                    ThemeToken::SecondaryText,
                )),
        )
        .child(phases);
    if !state.warnings.is_empty() || state.unmapped_total > 0 {
        body = body.child(warnings_summary(state));
    }
    if let Some(problem) = &state.problem {
        body = body.child(text(short_detail(problem), ThemeToken::Danger, false, true));
    }
    body.finish_view()
}

fn thread_label(jobs: u32) -> String {
    if jobs == 0 {
        "自动".into()
    } else {
        jobs.to_string()
    }
}

fn target_version_label(state: &State) -> &str {
    if !state.version.is_empty() {
        &state.version
    } else if state.java_target() {
        "Java 26.4"
    } else {
        "基岩版 1.26.60"
    }
}

fn metric(label: &str, value: impl Into<String>) -> View {
    stack()
        .gap(3)
        .child(detail(label))
        .child(text(value, ThemeToken::PrimaryText, true, true))
        .finish_view()
}

fn detail_badge(label: &str, color: ThemeToken) -> View {
    View::badge_styled(
        label,
        ViewStyle {
            color: Some(color),
            text_size: TextSizeToken::Small,
            ..default_style()
        },
    )
}

fn disabled_command(label: &str, id: &str) -> View {
    let mut node = button_action(label, id, "bmcbl:disabled-command:v1");
    if let ViewNode::Button(button) = &mut node {
        button.style.color = Some(ThemeToken::SecondaryText);
    }
    View::node(node)
}

fn stage_counts(stage: &str, done: u64, total: u64) -> String {
    match stage {
        "terrain" => format!("{} / {} 区块", number_text(done), number_text(total)),
        "archive" => format!("{} / {}", bytes_text(done), bytes_text(total)),
        _ => format!("{} / {}", number_text(done), number_text(total)),
    }
}

fn number_text(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn bytes_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", bytes as f64 / 1073741824.0)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / 1048576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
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
pub(super) fn stage_label(stage: &str) -> &str {
    match stage {
        "terrain" => "转换区块",
        "chunk-index" => "读取区块索引",
        "structures" => "转换结构",
        "poi" | "village-interests" => "转换村庄兴趣点",
        "maps" => "转换地图",
        "players" => "转换玩家",
        "level.dat" => "写入世界设置",
        "finalize" => "收尾",
        "archive" => "打包输出存档",
        "start" | "" => "准备转换",
        "create-world" => "创建目标存档",
        other => other,
    }
}

fn warnings_summary(state: &State) -> View {
    let desc = if state.unmapped_total > 0 {
        format!(
            "{} 条汇总记录 · {} 个未映射标识符",
            number_text(state.warnings.len() as u64),
            number_text(state.unmapped_total)
        )
    } else {
        format!(
            "{} 条汇总记录，可能包含数据调整或不支持的内容",
            number_text(state.warnings.len() as u64)
        )
    };
    preference_surface([preference_row(
        "转换警告",
        &desc,
        View::secondary_button("查看详情", "show-warnings"),
    )])
}

fn display_version(value: &str) -> String {
    if let Some(version) = value.strip_prefix("bedrock ") {
        format!("基岩版 {version}")
    } else if let Some(version) = value.strip_prefix("java ") {
        format!("Java 版 {version}")
    } else {
        value.to_owned()
    }
}

fn report_panel(state: &State, report: &ReportSummary) -> View {
    let is_archive = report.target_path.to_ascii_lowercase().ends_with(".zip")
        || report
            .target_path
            .to_ascii_lowercase()
            .ends_with(".mcworld");
    let open_label = if is_archive {
        "定位输出文件"
    } else {
        "打开保存位置"
    };
    let open = if state.awaiting_output.is_some() {
        disabled_command("正在打开…", "open-output")
    } else if state.native_ready() {
        View::button(open_label, "open-output")
    } else {
        disabled_command(open_label, "open-output")
    };
    let title = if report.clean {
        "转换完成"
    } else {
        "转换完成，需检查"
    };
    let subtitle = format!(
        "{} → {} · {}",
        display_version(&report.source_version),
        display_version(&report.target_version),
        duration_text(report.elapsed_ms)
    );
    let toolbar = row()
        .full_width()
        .gap(10)
        .child(
            stack()
                .gap(3)
                .child(View::title(title))
                .child(detail(subtitle)),
        )
        .child(open);
    let counts = row()
        .full_width()
        .gap(16)
        .child(metric("区块", number_text(report.chunks)))
        .child(metric("方块", number_text(report.blocks)))
        .child(metric("实体", number_text(report.entities)));
    let others = row()
        .full_width()
        .gap(16)
        .child(metric("方块实体", number_text(report.block_entities)))
        .child(metric("玩家", number_text(report.players)))
        .child(metric("地图", number_text(report.maps)));
    let mut body = stack().gap(14).child(toolbar).child(preference_surface([
        stack()
            .gap(5)
            .child(heading(if is_archive {
                "已保存地图包"
            } else {
                "已保存新存档"
            }))
            .child(detail(report.target_path.clone()))
            .finish_view(),
        counts.finish_view(),
        others.finish_view(),
    ]));
    if report.clean {
        body = body.child(detail("转换引擎未报告兼容性警告；建议打开新世界确认效果。"));
    } else {
        body = body.child(warnings_summary(state)).child(detail(
            "建议先检查受影响的方块、实体或规则，再将新存档加入游戏。",
        ));
    }
    if let Some(problem) = &state.problem {
        body = body.child(text(short_detail(problem), ThemeToken::Danger, false, true));
    }
    body.child(
        row()
            .full_width()
            .child(
                stack()
                    .gap(3)
                    .child(heading("下一步"))
                    .child(detail("保留源存档，使用新存档进行验证。")),
            )
            .child(View::secondary_button("查看日志", "show-log"))
            .child(View::secondary_button("再次转换", "retry-config")),
    )
    .finish_view()
}

fn interrupted_panel(state: &State, outcome: Interrupted) -> View {
    let (title, summary) = match outcome {
        Interrupted::Failed => (
            "转换未完成",
            "未收到成功完成的确认。请查看日志后修改设置或保存位置再试。",
        ),
        Interrupted::Cancelled => (
            "转换已取消",
            "转换已停止。可以检查保存位置和设置后重新开始。",
        ),
    };
    let mut panel = stack().gap(14).child(
        row()
            .full_width()
            .gap(10)
            .child(
                stack()
                    .gap(3)
                    .child(View::title(title))
                    .child(detail(summary)),
            )
            .child(View::button("返回设置", "retry-config")),
    );
    if let Some(problem) = &state.problem {
        panel = panel.child(preference_surface([stack()
            .gap(6)
            .child(heading("失败原因"))
            .child(text(short_detail(problem), ThemeToken::Danger, false, true))
            .finish_view()]));
    }
    panel = panel.child(preference_surface([preference_row(
        "转换日志",
        "查看转换过程与错误信息",
        View::secondary_button("查看日志", "show-log"),
    )]));
    if !state.warnings.is_empty() || state.unmapped_total > 0 {
        panel = panel.child(warnings_summary(state));
    }
    panel.finish_view()
}

fn short_detail(value: &str) -> String {
    let mut chars = value.chars();
    let mut summary: String = chars.by_ref().take(240).collect();
    if chars.next().is_some() {
        summary.push('…');
    }
    summary
}

fn pager(page: usize, count: usize, size: usize, previous: &str, next: &str) -> (usize, View) {
    let max_page = count.saturating_sub(1) / size;
    let page = page.min(max_page);
    let first = if count == 0 { 0 } else { page * size + 1 };
    let last = ((page + 1) * size).min(count);
    let toolbar = row()
        .full_width()
        .child(detail(format!("{first}–{last} / {count} 条")))
        .child(if page > 0 {
            View::secondary_button("上一页", previous)
        } else {
            disabled_command("上一页", previous)
        })
        .child(if page < max_page {
            View::secondary_button("下一页", next)
        } else {
            disabled_command("下一页", next)
        })
        .finish_view();
    (page, toolbar)
}

fn logs_modal(state: &State) -> Container {
    let (page, paging) = pager(
        state.log_page,
        state.log.len(),
        LOG_PAGE_SIZE,
        "log-previous",
        "log-next",
    );
    let mut root = stack().gap(12).child(detail(if state.running {
        "当前转换 · 最新日志在前"
    } else {
        "最近一次操作 · 最新日志在前"
    }));
    if state.log_dropped > 0 {
        root = root.child(detail(format!(
            "显示最近 {} 条；更早的日志仍可在启动器日志中查阅。",
            state.log.len()
        )));
    }
    if state.log.is_empty() {
        return root.child(detail("还没有日志。转换开始后会显示进度和诊断信息。"));
    }
    root = root.child(paging);
    let rows = state
        .log
        .iter()
        .rev()
        .skip(page * LOG_PAGE_SIZE)
        .take(LOG_PAGE_SIZE)
        .map(|record| {
            let (label, color) = match record.level {
                LogLevel::Debug => ("调试", ThemeToken::SecondaryText),
                LogLevel::Info => ("信息", ThemeToken::SecondaryText),
                LogLevel::Warn => ("警告", ThemeToken::PrimaryText),
                LogLevel::Error => ("错误", ThemeToken::Danger),
            };
            row()
                .full_width()
                .gap(12)
                .child(text(label, color, true, false))
                .child(detail(record.message.clone()))
                .finish_view()
        });
    root.child(preference_surface(rows))
}

pub(super) fn warning_label(code: &str) -> &str {
    match code {
        "unmapped-block" => "未映射方块",
        "unmapped-entity" => "未映射实体",
        "unmapped-item" => "未映射物品",
        "unmapped-biome" => "未映射生物群系",
        "dropped-field" => "目标版不支持的字段",
        "lossy" => "近似转换",
        "pruned" => "已裁剪",
        "skipped" => "已跳过",
        "unsupported-feature" => "不支持的功能",
        "notice" => "转换说明",
        other => other,
    }
}

fn warnings_modal(state: &State) -> Container {
    let count = state.warning_count();
    let (page, paging) = pager(
        state.warning_page,
        count,
        WARNING_PAGE_SIZE,
        "warning-previous",
        "warning-next",
    );
    let mut root = stack()
        .gap(12)
        .child(detail(format!(
            "{} 条汇总记录 · {} 个未映射标识符。次数为引擎报告的聚合数量。",
            state.warnings.len(),
            state.unmapped_total
        )))
        .child(
            row()
                .full_width()
                .child(View::input(
                    &state.warning_query,
                    "搜索标识符、警告类型或内容",
                    "warning-search",
                ))
                .child(if state.warning_query.is_empty() {
                    disabled_command("清除", "warning-clear")
                } else {
                    View::secondary_button("清除", "warning-clear")
                }),
        );
    if count == 0 {
        return root.child(detail(if state.warning_query.is_empty() {
            "当前没有详细警告记录。"
        } else {
            "没有匹配记录。可以清除搜索后查看全部。"
        }));
    }
    root = root.child(paging);
    let rows = state
        .warnings
        .iter()
        .filter(|w| state.warning_matches(w))
        .skip(page * WARNING_PAGE_SIZE)
        .take(WARNING_PAGE_SIZE)
        .map(|warning| {
            stack()
                .gap(4)
                .child(
                    row()
                        .full_width()
                        .gap(8)
                        .child(text(
                            warning_label(&warning.code),
                            ThemeToken::SecondaryText,
                            false,
                            false,
                        ))
                        .child(text(
                            warning.key.clone(),
                            ThemeToken::PrimaryText,
                            true,
                            true,
                        ))
                        .child(detail_badge(
                            &format!("{} 次", number_text(warning.count)),
                            ThemeToken::SecondaryText,
                        )),
                )
                .child(detail(warning.message.clone()))
                .finish_view()
        });
    root.child(preference_surface(rows))
}

fn cancel_modal(state: &State) -> Container {
    if !state.running {
        return stack().child(detail(if state.report.is_some() {
            "转换已完成，无需继续取消。"
        } else if state.interrupted == Some(Interrupted::Cancelled) {
            "转换已取消。关闭此窗口返回任务结果。"
        } else {
            "转换已经结束。关闭此窗口查看结果。"
        }));
    }
    if state.cancel_requested {
        return stack().child(detail(
            "已请求取消，等待引擎安全停止。关闭此窗口不会撤销取消请求。",
        ));
    }
    let mut confirmation = button("确认取消", "confirm-cancel");
    if let ViewNode::Button(button) = &mut confirmation {
        button.style.color = Some(ThemeToken::Danger);
    }
    stack()
        .gap(14)
        .child(detail(
            "当前转换尚未结束。取消后这次任务未完成，不应将未完成的输出作为可用存档。",
        ))
        .child(detail("点右上角 X 或按 Esc 继续转换。"))
        .child(
            row()
                .full_width()
                .child(stack().gap(0))
                .child(View::node(confirmation)),
        )
}

fn native_setup(state: &State) -> Container {
    use NativeComponentStatus as Status;
    let bundled = state.bundled_native();
    let (status, label, description) = match state.native {
        Native::Missing if state.problem.is_some() => (
            Status::Failed,
            "需要处理",
            "转换组件尚未就绪。源世界不会因此被修改。",
        ),
        Native::Missing if bundled => (
            Status::Inactive,
            "待授权",
            "当前安装包已附带此平台的转换组件，无需联网。BMCBL 校验并授权后即可处理存档。",
        ),
        Native::Missing => (
            Status::Missing,
            "未安装",
            "转换在本机完成。首次使用时需要下载、校验并授权原生组件。",
        ),
        Native::Resolving(_) => (Status::Checking, "检查中", "正在识别系统和硬件平台。"),
        Native::FetchingRegistry(_) | Native::FetchingRelease(_) => {
            (Status::Checking, "检查中", "正在查找当前版本的原生组件。")
        }
        Native::Downloading { .. } => (
            Status::Downloading,
            "下载中",
            "正在下载与当前平台匹配的组件。",
        ),
        Native::Installing { .. } => (
            Status::AwaitingApproval,
            "校验与授权",
            "BMCBL 正在校验组件；请在授权窗口确认是否信任。",
        ),
        Native::Loading(_) | Native::Creating(..) => {
            (Status::Loading, "加载中", "正在加载已授权的组件。")
        }
        Native::Ready(_) => (Status::Ready, "已就绪", "转换组件已就绪。"),
    };
    let mut panel =
        NativeComponentPanel::new("世界转换组件", status, label).description(description);
    if let Some(problem) = &state.problem {
        panel = panel.detail(short_detail(problem));
    }
    if matches!(state.native, Native::Missing) {
        panel = panel.primary(
            if bundled {
                "校验并授权本地组件"
            } else if state.problem.is_some() {
                "重新安装"
            } else {
                "下载并安装"
            },
            "install-native",
        );
        if !bundled {
            panel = panel.secondary(
                if state.show_advanced {
                    "收起"
                } else {
                    "已有组件"
                },
                "advanced",
            );
        } else if !state.log.is_empty() {
            panel = panel.secondary("查看日志", "show-log");
        }
    } else if !state.log.is_empty() {
        panel = panel.secondary("查看日志", "show-log");
    }
    let mut page = stack().gap(12).child(panel.finish());
    if !bundled && matches!(state.native, Native::Missing) && state.show_advanced {
        page = page.child(preference_surface([stack()
            .gap(8)
            .child(heading("已有组件"))
            .child(detail("只加载已在 BMCBL 中授权的组件，留空恢复内置摘要。"))
            .child(
                row()
                    .full_width()
                    .child(View::input(
                        &state.digest_input,
                        "SHA-256（64 位十六进制）",
                        "digest-input",
                    ))
                    .child(View::secondary_button("保存并加载", "save-digest"))
                    .child(View::secondary_button("查看日志", "show-log")),
            )
            .finish_view()]));
    }
    page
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
    fn workbench_keeps_only_relevant_actions_and_exposes_all_preferences() {
        use bmcbl_plugin_api::native::InstanceHandle;
        let mut state = State {
            native: Native::Ready(InstanceHandle(0)),
            compression: 6,
            ..State::default()
        };
        let actions = |tree: &ViewTree| {
            tree.nodes
                .iter()
                .filter_map(|n| match n {
                    ViewNode::Button(b) => Some(b.action_id.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let empty = render(&state, PAGE_ID);
        assert_eq!(actions(&empty), ["world-settings", "customize"]);
        let pickers = |tree: &ViewTree| {
            tree.nodes
                .iter()
                .filter_map(|node| match node {
                    ViewNode::Input(input) => PathPicker::decode(input.action_value.as_deref()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let fields = pickers(&empty);
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].choices.len(), 2);
        assert_eq!(fields[1].choices.len(), 2);
        state.info = Some(WorldInfo {
            level_name: "转换测试世界".into(),
            edition: "bedrock".into(),
            version: "1.26.60.5".into(),
            ..Default::default()
        });
        state.source = "D:\\UI Preview\\World".into();
        state.target = "D:\\UI Preview\\Converted".into();
        let ready = render(&state, PAGE_ID);
        assert!(actions(&ready).contains(&"start".to_owned()));
        state.target = state.source.clone();
        let invalid = render(&state, PAGE_ID);
        assert!(!actions(&invalid).contains(&"start".to_owned()));
        assert!(
            pickers(&invalid)
                .iter()
                .any(|picker| picker.error.is_some())
        );
        state.target = "D:\\UI Preview\\Converted".into();
        let advanced = render(&state, OPTIONS_PAGE_ID);
        assert_eq!(
            advanced
                .nodes
                .iter()
                .filter(|node| matches!(node, ViewNode::Toggle(_)))
                .count(),
            CONTENT.len()
        );
        state.running = true;
        state.stage = "terrain".into();
        state.done = 38;
        state.total = 100;
        let running = render(&state, PAGE_ID);
        assert_eq!(actions(&running), ["show-log", "cancel"]);
    }
    fn strings(tree: &ViewTree) -> Vec<String> {
        tree.nodes
            .iter()
            .filter_map(|node| match node {
                ViewNode::Text(text) => Some(text.text.clone()),
                ViewNode::Badge(badge) => Some(badge.label.clone()),
                ViewNode::Progress(progress) => Some(progress.label.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn result_is_not_stacked_below_inputs_and_detailed_warnings_are_modal_only() {
        let mut state = State {
            native: Native::Ready(bmcbl_plugin_api::native::InstanceHandle(0)),
            report: Some(ReportSummary {
                clean: false,
                chunks: 1234,
                target_path: "D:/synthetic/out".into(),
                ..Default::default()
            }),
            warnings: (0..25)
                .map(|n| worldport_protocol::WarningRow {
                    code: "unmapped-block".into(),
                    key: format!("test-id-{n:02}"),
                    message: format!("example detail {n}"),
                    count: 5,
                })
                .collect(),
            unmapped_total: 25,
            ..Default::default()
        };
        state.note(LogLevel::Error, "synthetic private diagnostic line");
        let result = render(&state, PAGE_ID);
        assert!(
            !result
                .nodes
                .iter()
                .any(|node| matches!(node, ViewNode::Input(_)))
        );
        let text = strings(&result).join("\n");
        assert!(text.contains("转换完成，需检查") && text.contains("1,234") && text.contains("25"));
        assert!(!text.contains("test-id") && !text.contains("synthetic private diagnostic line"));
        let warnings = strings(&render(&state, WARNINGS_PAGE_ID)).join("\n");
        assert!(warnings.contains("test-id-00") && !warnings.contains("test-id-04"));
        state.warning_page = 1;
        let warnings = strings(&render(&state, WARNINGS_PAGE_ID)).join("\n");
        assert!(warnings.contains("test-id-04") && !warnings.contains("test-id-00"));
        state.warning_query = "未映射方块".into();
        assert_eq!(state.warning_count(), 25);
        state.warning_query = "TEST-ID-24".into();
        let warnings = strings(&render(&state, WARNINGS_PAGE_ID)).join("\n");
        assert!(warnings.contains("test-id-24") && !warnings.contains("test-id-10"));
        assert!(
            strings(&render(&state, LOG_PAGE_ID))
                .join("\n")
                .contains("synthetic private diagnostic line")
        );
    }

    #[test]
    fn progress_has_no_fictitious_denominator_or_active_worker_metric() {
        let mut state = State {
            native: Native::Ready(bmcbl_plugin_api::native::InstanceHandle(0)),
            running: true,
            stage: "level.dat".into(),
            jobs: 8,
            ..Default::default()
        };
        let tree = render(&state, PAGE_ID);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|n| matches!(n, ViewNode::Progress(_)))
        );
        let text = strings(&tree).join("\n");
        assert!(text.contains("暂无法估算") && text.contains("线程配置 · 8"));
        state.stage = "terrain".into();
        state.done = 42;
        state.total = 100;
        state.stage_rate = Some(36.0);
        state.workers = Some((5, 8));
        state.eta_ms = 3_000;
        let text = strings(&render(&state, PAGE_ID)).join("\n");
        assert!(
            text.contains("42%") && text.contains("42 / 100 区块") && text.contains("36 区块/秒")
        );
        assert!(text.contains("不是整个任务") && text.contains("活跃转换线程 5/8 · 最近采样"));
        state.cancel_requested = true;
        let text = strings(&render(&state, CANCEL_PAGE_ID)).join("\n");
        assert!(text.contains("等待引擎安全停止"));
    }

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
