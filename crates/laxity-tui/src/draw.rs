//! the panels the viewer draws, one method of App per panel.

use super::*;

pub(crate) fn waiting_panel(title: &str, message: &str, detail: &str) -> Paragraph<'static> {
    Paragraph::new(vec![
        Line::from(""),
        Line::from(Span::styled(
            message.to_string(),
            Style::default().fg(WARNING).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(detail.to_string(), Style::default().fg(DIM))),
    ])
    .alignment(Alignment::Center)
    .wrap(Wrap { trim: true })
    .block(panel(title.to_string(), BORDER))
}

pub(crate) fn memory_slab_line(
    region: &RegionScene,
    width: usize,
    value_max: f64,
    color: Color,
) -> Line<'static> {
    let mut cells = vec![("░", Style::default().fg(FAINT)); width];
    for placement in &region.placements {
        if !region.range.contains(placement.range) {
            continue;
        }
        let offset = placement.range.start - region.range.start;
        let start = (offset.saturating_mul(width as u64) / region.range.size) as usize;
        let end_offset = offset.saturating_add(placement.range.size);
        let end = end_offset
            .saturating_mul(width as u64)
            .div_ceil(region.range.size) as usize;
        let intensity = placement
            .metric_value
            .map(|value| {
                if value_max <= f64::EPSILON {
                    0
                } else {
                    (value.abs() / value_max * 3.0).round() as usize
                }
            })
            .unwrap_or(0)
            .min(3);
        let symbol = ["░", "▒", "▓", "█"][intensity];
        let placement_style = Style::default().fg(if placement.active { ACCENT } else { color });
        for cell in cells
            .iter_mut()
            .take(end.clamp(start + 1, width))
            .skip(start.min(width.saturating_sub(1)))
        {
            *cell = (symbol, placement_style);
        }
    }

    let mut spans = Vec::with_capacity(width + 3);
    spans.push(Span::styled("   ╱", Style::default().fg(color)));
    spans.extend(
        cells
            .into_iter()
            .map(|(symbol, style)| Span::styled(symbol, style)),
    );
    spans.push(Span::styled("╱│", Style::default().fg(color)));
    Line::from(spans)
}

pub(crate) fn flow_line(label: &str, target: &str, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<18}"), Style::default().fg(DIM)),
        Span::styled("────────► ", Style::default().fg(FAINT)),
        Span::styled(
            target.to_string(),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])
}

pub(crate) fn key_value(label: &str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<13}"), Style::default().fg(FAINT)),
        Span::styled(value, Style::default().fg(color)),
    ])
}

pub(crate) fn panel(title: impl Into<String>, border: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title(Span::styled(
            title.into(),
            Style::default().fg(border).add_modifier(Modifier::BOLD),
        ))
}

pub(crate) fn metric(value: String) -> Span<'static> {
    Span::styled(value, Style::default().fg(FG))
}

pub(crate) fn warning_metric(value: String) -> Span<'static> {
    let color = if value.starts_with('0') { DIM } else { WARNING };
    Span::styled(value, Style::default().fg(color))
}

pub(crate) fn separator() -> Span<'static> {
    Span::styled("   ·   ", Style::default().fg(FAINT))
}

impl App {
    pub(crate) fn draw(&mut self, frame: &mut Frame, elapsed: Duration, now: Instant) {
        let screen = frame.area();
        self.region_areas.clear();
        if self.view == View::Memory {
            self.draw_memory_view(frame, screen, now);
            self.effects
                .process_effects(elapsed.into(), frame.buffer_mut(), screen);
            return;
        }
        if self.view == View::Audit {
            self.draw_audit_view(frame, screen);
            self.effects
                .process_effects(elapsed.into(), frame.buffer_mut(), screen);
            return;
        }
        let experiment = self.display_state.as_ref();

        if screen.width >= WIDE_MIN_WIDTH && screen.height >= WIDE_MIN_HEIGHT {
            let log_height = if screen.height >= 36 { 7 } else { 5 };
            let areas = Layout::vertical([
                Constraint::Length(7),
                Constraint::Min(12),
                Constraint::Length(log_height),
            ])
            .split(screen);
            let dashboard =
                Layout::vertical([Constraint::Min(9), Constraint::Length(9)]).split(areas[1]);
            let upper =
                Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)])
                    .split(dashboard[0]);

            self.header_area = areas[0];
            self.memory_area = upper[0];
            self.draw_status(frame, areas[0], now);
            self.draw_memory_topology(frame, upper[0], experiment);
            self.draw_current_job(frame, upper[1], experiment);
            self.draw_comparison(frame, dashboard[1], experiment);
            self.draw_log(frame, areas[2]);
        } else {
            let areas = Layout::vertical([
                Constraint::Length(7),
                Constraint::Min(7),
                Constraint::Length(5),
            ])
            .split(screen);
            self.header_area = areas[0];
            self.memory_area = areas[1];
            self.draw_status(frame, areas[0], now);
            self.draw_compact_dashboard(frame, areas[1], experiment);
            self.draw_log(frame, areas[2]);
        }

        self.effects
            .process_effects(elapsed.into(), frame.buffer_mut(), screen);
    }

    /// the audit screen: the objects that landed in declared regions, the selected one's overlaps, and the total as the lower bound it is.
    pub(crate) fn draw_audit_view(&mut self, frame: &mut Frame, screen: Rect) {
        let areas = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(6),
            Constraint::Min(6),
            Constraint::Length(3),
        ])
        .split(screen);

        let Some(model) = self.audit.as_ref() else {
            let reason = self.audit_error.clone().unwrap_or_else(|| {
                "no audit: pass --elf and --characterisation, and --app for the window".to_string()
            });
            frame.render_widget(
                Paragraph::new(reason).block(Block::bordered().title(" placement audit ")),
                screen,
            );
            return;
        };

        frame.render_widget(
            Paragraph::new(format!(
                "{}  window {} cycles",
                truncate_middle(&model.source, 50),
                model.window_cycles
            ))
            .block(Block::bordered().title(" placement audit ")),
            areas[0],
        );

        let mut rows: Vec<Line> = Vec::new();
        for (index, object) in model.objects.iter().enumerate() {
            let marker = if index == self.selected_object {
                ">"
            } else {
                " "
            };
            rows.push(Line::from(format!(
                "{marker} {:<16} {:>9} B  {}",
                truncate_middle(&object.name, 16),
                object.bytes,
                object.regions
            )));
        }
        frame.render_widget(
            Paragraph::new(rows).block(Block::bordered().title(" objects, largest first ")),
            areas[1],
        );

        let selected = model.objects.get(self.selected_object);
        let mut lower: Vec<Line> = Vec::new();
        let run_time = selected.is_some_and(|object| object.run_time);
        let title = if self.audit_what_if || run_time {
            for line in model.what_if(self.selected_object) {
                lower.push(Line::from(format!("  {:<8} {}", line.region, line.verdict)));
                // the basis and the image sit behind the provenance key here for the reason they do in the overlaps pane: one row per region stays readable and the evidence is one keypress away.
                if self.audit_provenance {
                    for term in &line.terms {
                        lower.push(Line::from(format!(
                            "    {:<22} {}",
                            term.endpoint, term.detail
                        )));
                    }
                }
            }
            if run_time {
                " placed at run time, so priced per region, p for provenance "
            } else {
                " what if it were placed elsewhere, Tab to go back "
            }
        } else {
            match selected {
                Some(object) if object.overlaps.is_empty() => lower.push(Line::from(
                    "  no requester touches a region this object is in",
                )),
                Some(object) => {
                    lower.push(Line::from(format!(
                        "  {:<20} {:<6} {:<13} {:>8} {:>12} {}",
                        "requester", "region", "coefficient", "xacts", "estimate", "basis"
                    )));
                    for overlap in &object.overlaps {
                        lower.push(Line::from(format!(
                            "  {:<20} {:<6} {:<13} {:>8} {:>12} {}",
                            truncate_middle(&overlap.endpoint, 20),
                            overlap.region,
                            overlap.coefficient,
                            overlap.xacts,
                            overlap.estimate,
                            overlap.basis
                        )));
                        if self.audit_provenance {
                            lower.push(Line::from(format!(
                                "    {}",
                                overlap.provenance.clone().unwrap_or_else(|| {
                                    "no source, because there is no measurement".to_string()
                                })
                            )));
                        }
                    }
                }
                None => lower.push(Line::from("  no object landed in a declared region")),
            }
            if self.audit_provenance {
                " overlaps with provenance, p to fold "
            } else {
                " overlaps, p for provenance, Tab for what if "
            }
        };
        frame.render_widget(
            Paragraph::new(lower).block(Block::bordered().title(title)),
            areas[2],
        );

        frame.render_widget(
            Paragraph::new(model.total_text()).block(Block::bordered().title(" cost ")),
            areas[3],
        );
    }

    pub(crate) fn draw_memory_view(&mut self, frame: &mut Frame, screen: Rect, now: Instant) {
        let areas = Layout::vertical([
            Constraint::Length(7),
            Constraint::Min(10),
            Constraint::Length(4),
        ])
        .split(screen);
        self.header_area = areas[0];
        self.memory_area = areas[1];
        self.draw_status(frame, areas[0], now);

        let region_count = self.device.device.memory_regions.len();
        if region_count > 0 {
            self.selected_region %= region_count;
        }
        let selected = self
            .device
            .device
            .memory_regions
            .keys()
            .nth(self.selected_region)
            .cloned();
        let scene_key = (
            self.device.topology_revision,
            self.display_state
                .as_ref()
                .map(|state| state.measurement.sequence),
            self.metric,
            selected.clone(),
        );
        if self.memory_scene_key.as_ref() != Some(&scene_key) {
            self.memory_scene = Some(MemorySceneModel::build(
                &self.device,
                &self.measurements,
                self.display_state.as_ref(),
                self.metric,
                selected.as_ref(),
            ));
            self.memory_scene_key = Some(scene_key);
        }
        let scene = self
            .memory_scene
            .as_ref()
            .expect("a memory scene is built before rendering");
        Self::draw_memory_scene(frame, areas[1], scene, &mut self.region_areas);
        Self::draw_memory_footer(frame, areas[2], scene);
    }

    pub(crate) fn draw_memory_scene(
        frame: &mut Frame,
        area: Rect,
        scene: &MemorySceneModel,
        region_areas: &mut BTreeMap<MemoryRegionId, Rect>,
    ) {
        let title = format!(
            " logical address slabs ╱ {} ╱ {} ",
            scene.metric.label(),
            scene.device_label
        );
        let block = panel(title, BORDER);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if scene.regions.is_empty() {
            frame.render_widget(
                Paragraph::new("device profile declares no memory regions")
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(WARNING)),
                inner,
            );
            return;
        }

        let max_size = scene
            .regions
            .iter()
            .map(|region| region.range.size)
            .max()
            .unwrap_or(1)
            .max(1);
        let max_bar_width = inner.width.saturating_sub(5).clamp(8, 72) as usize;
        let values: Vec<_> = scene
            .regions
            .iter()
            .flat_map(|region| {
                region
                    .placements
                    .iter()
                    .filter_map(|placement| placement.metric_value)
                    .chain(region.metric_value)
            })
            .collect();
        let value_max = values.iter().copied().map(f64::abs).fold(0.0_f64, f64::max);
        let compact = inner.height < scene.regions.len() as u16 * 3;
        let stride = if compact { 2 } else { 3 };
        let mut lines = Vec::new();

        for (index, region) in scene.regions.iter().enumerate() {
            let y = inner.y.saturating_add(lines.len() as u16);
            if y >= inner.bottom() {
                break;
            }
            let color = if region.selected {
                SUCCESS
            } else if region.activity == Activity::Inactive {
                region_color(index)
            } else {
                activity_color(region.activity)
            };
            region_areas.insert(
                region.id.clone(),
                Rect::new(inner.x, y, inner.width, stride.min(inner.bottom() - y)),
            );
            let metric = region
                .metric_value
                .map(|value| format!("{} {:.1}", scene.metric.label(), value))
                .unwrap_or_else(|| format!("{} unavailable", scene.metric.label()));
            lines.push(Line::from(vec![
                Span::styled(
                    if region.selected { "▎ " } else { "· " },
                    Style::default().fg(color),
                ),
                Span::styled(
                    format!("{:<8}", region.label),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "{}..{}  ",
                        format_address(region.range.start),
                        region
                            .range
                            .end()
                            .map(format_address)
                            .unwrap_or_else(|| "invalid".to_string())
                    ),
                    Style::default().fg(DIM),
                ),
                Span::styled(
                    metric,
                    Style::default().fg(metric_color(scene.metric, region.metric_value)),
                ),
            ]));

            let width = ((region.range.size.saturating_mul(max_bar_width as u64) / max_size)
                as usize)
                .clamp(4, max_bar_width);
            lines.push(memory_slab_line(region, width, value_max, color));
            if !compact {
                let placement_text = if region.placements.is_empty() {
                    "no measured placement ranges".to_string()
                } else {
                    region
                        .placements
                        .iter()
                        .map(|placement| {
                            let value = placement
                                .metric_value
                                .map(|value| format!(" · {} {value:.1}", scene.metric.label()))
                                .unwrap_or_default();
                            format!(
                                "{} {}{value}",
                                placement.label,
                                format_range(placement.range.start, placement.range.end())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                lines.push(Line::from(Span::styled(
                    format!("    {placement_text}"),
                    Style::default().fg(FAINT),
                )));
            }
        }

        frame.render_widget(Paragraph::new(lines), inner);
    }

    pub(crate) fn draw_memory_footer(frame: &mut Frame, area: Rect, scene: &MemorySceneModel) {
        let selected = scene.regions.iter().find(|region| region.selected);
        let first = selected
            .map(|region| {
                format!(
                    "selected {} · {} · {} placement range(s)",
                    region.label,
                    format_range(region.range.start, region.range.end()),
                    region.placements.len()
                )
            })
            .unwrap_or_else(|| "no memory region selected".to_string());
        let flow = scene.flows.first().map(|flow| {
            let target = flow
                .target_region_id
                .as_ref()
                .and_then(|id| scene.regions.iter().find(|region| &region.id == id))
                .map(|region| region.label.as_str())
                .unwrap_or("unknown target");
            format!("   ·   {} ───► {target}", flow.label)
        });
        let topology = if scene.physical_topology_available {
            "profile declares verified physical topology"
        } else {
            "logical address view · physical interconnect unavailable"
        };
        let lines = vec![
            Line::from(vec![
                Span::styled(first, Style::default().fg(FG)),
                Span::styled(flow.unwrap_or_default(), Style::default().fg(WARNING)),
            ]),
            Line::from(vec![
                Span::styled(topology, Style::default().fg(FAINT)),
                Span::styled(
                    "   ·   ↑/↓ select   tab metric   m dashboard   q quit",
                    Style::default().fg(DIM),
                ),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(lines).block(panel(" memory view controls ", BORDER)),
            area,
        );
    }

    pub(crate) fn draw_status(&self, frame: &mut Frame, area: Rect, now: Instant) {
        let health = self.health(now);
        let record_style = if self.record_error.is_some() {
            DANGER
        } else {
            DIM
        };
        let record_label = if self.record_error.is_some() {
            format!("failed · {}", self.record_label)
        } else {
            self.record_label.clone()
        };
        let simulated_profile = self
            .adapter
            .metadata()
            .filter(|metadata| metadata.simulated)
            .map(|_| self.device.device.id.to_string());
        let simulated = simulated_profile.is_some();
        let source = if simulated && area.width < WIDE_MIN_WIDTH {
            self.source.concise_label()
        } else {
            self.source.label()
        };
        let (source_label, profile_label, record_label) = fit_status_labels(
            &source,
            simulated_profile.as_deref(),
            &record_label,
            area.width.saturating_sub(2) as usize,
        );
        let clock = self
            .adapter
            .metadata()
            .as_ref()
            .map(|metadata| format!("{:.3} MHz CYCCNT", metadata.cyccnt_hz as f64 / 1_000_000.0))
            .unwrap_or_else(|| "clock waiting".to_string());
        let mut source_line = vec![Span::styled(source_label, Style::default().fg(ACCENT_ALT))];
        if let Some(profile_label) = profile_label {
            source_line.push(Span::styled(PROFILE_SEPARATOR, Style::default().fg(FAINT)));
            source_line.push(Span::styled(profile_label, Style::default().fg(WARNING)));
            source_line.push(Span::styled(
                SIMULATED_SEPARATOR,
                Style::default().fg(FAINT),
            ));
            source_line.push(Span::styled(
                SIMULATED_LABEL,
                Style::default()
                    .fg(Color::Black)
                    .bg(DANGER)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        source_line.push(Span::styled(
            if simulated {
                SIMULATED_RECORD_SEPARATOR
            } else {
                RECORD_SEPARATOR
            },
            Style::default().fg(FAINT),
        ));
        source_line.push(Span::styled(
            record_label,
            Style::default().fg(record_style),
        ));

        let lines = vec![
            Line::from(vec![
                Span::styled("● ", Style::default().fg(health.color())),
                Span::styled(
                    health.label(),
                    Style::default()
                        .fg(health.color())
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("   ·   m view   ·   q quit", Style::default().fg(FAINT)),
            ])
            .alignment(Alignment::Center),
            Line::from(source_line).alignment(Alignment::Center),
            Line::from(vec![
                metric(clock),
                separator(),
                metric(format_rate(self.rate.bytes_per_second)),
                separator(),
                metric(format!(
                    "{} frames",
                    comma(self.telemetry.stats.accepted_frames)
                )),
                separator(),
                metric(format!("{} records", comma(self.telemetry.stats.records))),
            ])
            .alignment(Alignment::Center),
            Line::from(vec![
                warning_metric(format!(
                    "{} crc rejects",
                    comma(self.telemetry.stats.crc_rejections)
                )),
                separator(),
                warning_metric(format!("{} seq gaps", comma(self.telemetry.stats.gaps))),
                separator(),
                warning_metric(format!(
                    "{} target drops",
                    comma(self.telemetry.stats.dropped as u64)
                )),
            ])
            .alignment(Alignment::Center),
            Line::from(vec![
                Span::styled("last byte ", Style::default().fg(FAINT)),
                Span::styled(age(self.last_byte, now), Style::default().fg(FG)),
                separator(),
                Span::styled("last valid frame ", Style::default().fg(FAINT)),
                Span::styled(age(self.last_frame, now), Style::default().fg(FG)),
                separator(),
                Span::styled(
                    format!("{} received", format_bytes(self.total_bytes)),
                    Style::default().fg(DIM),
                ),
            ])
            .alignment(Alignment::Center),
        ];

        frame.render_widget(
            Paragraph::new(lines).block(panel(" laxity ╱ memory telemetry ", health.color())),
            area,
        );
    }

    pub(crate) fn draw_memory_topology(
        &self,
        frame: &mut Frame,
        area: Rect,
        state: Option<&ExperimentState>,
    ) {
        let title = " logical memory topology ╱ traffic flow ";
        let Some(state) = state else {
            frame.render_widget(
                waiting_panel(
                    title,
                    "waiting for placement metadata",
                    "regions appear after profile and placement metadata",
                ),
                area,
            );
            return;
        };
        if state.regions.is_empty() {
            let lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "record accepted · placement metadata unavailable",
                    Style::default().fg(WARNING).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    format!(
                        "placement {} · containing region unavailable",
                        state.measurement.placement_id
                    ),
                    Style::default().fg(DIM),
                )),
            ];
            frame.render_widget(
                Paragraph::new(lines)
                    .alignment(Alignment::Center)
                    .block(panel(title, WARNING)),
                area,
            );
            return;
        }

        let inference = placement_name(
            state.inference.as_ref(),
            state.measurement.placement_id.to_string(),
        );
        let requester = state
            .measurement
            .requester
            .as_ref()
            .map(|load| {
                placement_name(
                    state.requester_target.as_ref(),
                    load.target_placement_id
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "unknown".to_string()),
                )
            })
            .unwrap_or_else(|| "off".to_string());
        let mut lines = vec![
            flow_line("workload", &inference, ACCENT),
            flow_line(
                state.requester_label.as_deref().unwrap_or("requester"),
                &requester,
                WARNING,
            ),
            Line::from(Span::styled(
                relation_message(state.relation),
                Style::default()
                    .fg(relation_color(state.relation))
                    .add_modifier(Modifier::BOLD),
            ))
            .alignment(Alignment::Center),
        ];

        let detailed =
            area.height.saturating_sub(2) >= (state.regions.len() as u16).saturating_mul(2) + 4;
        for region in &state.regions {
            let color = activity_color(region.activity);
            let arena = region
                .active_placement
                .as_ref()
                .unwrap_or(&region.placement);
            let activity = region_activity_label(region);
            let marker = if region.activity == Activity::Inactive {
                "·"
            } else {
                "▎"
            };
            if detailed {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{marker} {:<8}", region.region.label),
                        Style::default().fg(color),
                    ),
                    Span::styled(
                        format!("  [{activity}]"),
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                ]));
                lines.push(Line::from(Span::styled(
                    format!(
                        "    arena {} · {} · cell n {}",
                        arena_range(arena),
                        format_arena_size(arena.range.size),
                        comma(region.samples as u64)
                    ),
                    Style::default().fg(DIM),
                )));
            } else {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{marker} {:<7}", region.region.label),
                        Style::default().fg(color),
                    ),
                    Span::styled(
                        format!(
                            " {} + {} ",
                            format_address(arena.range.start),
                            format_arena_size(arena.range.size)
                        ),
                        Style::default().fg(DIM),
                    ),
                    Span::styled(format!("[{activity}]"), Style::default().fg(color)),
                ]));
            }
        }
        lines.push(
            Line::from(Span::styled(
                "logical regions from device profile · placements are measured ranges",
                Style::default().fg(FAINT),
            ))
            .alignment(Alignment::Center),
        );

        frame.render_widget(Paragraph::new(lines).block(panel(title, BORDER)), area);
    }

    pub(crate) fn draw_current_job(
        &self,
        frame: &mut Frame,
        area: Rect,
        state: Option<&ExperimentState>,
    ) {
        let title = " current observed cell ╱ wall cycles ";
        let Some(state) = state else {
            frame.render_widget(
                waiting_panel(
                    title,
                    "waiting for an observed record",
                    "latency and arena appear after it",
                ),
                area,
            );
            return;
        };

        let clock_hz = observed_clock(&self.adapter);
        let inference = placement_name(
            state.inference.as_ref(),
            state.measurement.placement_id.to_string(),
        );
        let arena = state
            .inference
            .as_ref()
            .map(|placement| {
                format!(
                    "{} + {}",
                    format_address(placement.range.start),
                    format_arena_size(placement.range.size)
                )
            })
            .unwrap_or_else(|| "metadata unavailable".to_string());
        let requester = state
            .measurement
            .requester
            .as_ref()
            .map(|load| {
                format!(
                    "{} · {}",
                    placement_name(
                        state.requester_target.as_ref(),
                        load.target_placement_id
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "unknown".to_string()),
                    ),
                    aggressor_index_label(state)
                )
            })
            .unwrap_or_else(|| "off".to_string());
        let mut lines = vec![
            key_value(
                "mode",
                format!(
                    "{} · {}",
                    mode_label(state.mode),
                    relation_label(state.relation)
                ),
                relation_color(state.relation),
            ),
            key_value("inference", inference, ACCENT),
            key_value("arena", arena, FG),
            key_value("requester", requester, WARNING),
            key_value(
                "latest",
                state
                    .measurement
                    .metrics
                    .execution_cycles
                    .map(|cycles| format_cycle_time(cycles, clock_hz))
                    .unwrap_or_else(|| "unavailable".to_string()),
                FG,
            ),
            key_value(
                "off p50",
                optional_cycles(state.baseline.map(|statistics| statistics.p50)),
                ACCENT_ALT,
            ),
            key_value(
                "cell p50",
                state
                    .current
                    .map(|statistics| {
                        format!(
                            "{} · n {}",
                            comma(statistics.p50),
                            comma(statistics.count as u64)
                        )
                    })
                    .unwrap_or_else(|| "waiting".to_string()),
                FG,
            ),
            key_value(
                "p50 penalty",
                state
                    .penalty
                    .map(format_penalty)
                    .unwrap_or_else(|| "waiting for own off cell".to_string()),
                penalty_color(state.penalty),
            ),
        ];
        if state.mode == Mode::Contention {
            let progress = state
                .measurement
                .metrics
                .requester_progress
                .unwrap_or_default();
            let proof = match state.requester_advanced {
                Some(true) => format!("advanced · counter {}", comma(progress)),
                Some(false) => format!("pending · counter {}", comma(progress)),
                None => "unavailable".to_string(),
            };
            lines.push(key_value("requester proof", proof, DIM));
        }
        lines.push(Line::from(Span::styled(
            "wall cycles mix preemption + contention",
            Style::default().fg(FAINT),
        )));
        lines.push(Line::from(Span::styled(
            format!(
                "p50 windows retain ≤ {} samples/cell",
                comma(SAMPLE_LIMIT as u64)
            ),
            Style::default().fg(FAINT),
        )));

        frame.render_widget(Paragraph::new(lines).block(panel(title, BORDER)), area);
    }

    pub(crate) fn draw_comparison(
        &self,
        frame: &mut Frame,
        area: Rect,
        state: Option<&ExperimentState>,
    ) {
        let Some(state) = state else {
            frame.render_widget(
                waiting_panel(
                    " placement comparison ╱ exact experiment cells ",
                    "waiting for comparable experiment cells",
                    "p50 appears as each cell arrives",
                ),
                area,
            );
            return;
        };

        let minimum = state
            .comparisons
            .iter()
            .filter_map(PlacementStats::p50)
            .min();
        let maximum = state
            .comparisons
            .iter()
            .filter_map(PlacementStats::p50)
            .max();
        let max_penalty = state
            .comparisons
            .iter()
            .filter_map(|stats| stats.penalty)
            .map(|penalty| penalty.cycles.unsigned_abs())
            .max()
            .unwrap_or(1)
            .max(1);
        let max_median = maximum.unwrap_or(1).max(1);
        let bar_width = area.width.saturating_sub(99).clamp(8, 28) as usize;

        let rows = state.comparisons.iter().enumerate().map(|(index, stats)| {
            let current = state.measurement.placement_id == stats.placement.id;
            let marker = if current { "▎" } else { " " };
            let best = if stats.observed_best {
                " · observed best"
            } else {
                ""
            };
            let change = comparison_change(state.mode, stats, minimum);
            let fill = match (state.mode, stats.p50(), stats.penalty) {
                (Mode::Baseline, Some(median), _) => {
                    (median * bar_width as u64 / max_median) as usize
                }
                (Mode::Contention, _, Some(penalty)) => {
                    (penalty.cycles.unsigned_abs() * bar_width as u64 / max_penalty) as usize
                }
                _ => 0,
            }
            .min(bar_width);
            let row_color = if current {
                ACCENT
            } else if stats.observed_best {
                SUCCESS
            } else {
                region_color(index)
            };
            let bar_color = if state.mode == Mode::Baseline {
                row_color
            } else {
                penalty_color(stats.penalty)
            };

            Row::new(vec![
                Cell::from(Line::from(vec![
                    Span::styled(marker, Style::default().fg(ACCENT)),
                    Span::styled(
                        format!(" {}{}", placement_label(&stats.placement), best),
                        Style::default().fg(row_color),
                    ),
                ])),
                Cell::from(comma(stats.samples() as u64)),
                Cell::from(optional_cycles(stats.p50())),
                Cell::from(optional_cycles(
                    stats.baseline.map(|statistics| statistics.p50),
                )),
                Cell::from(change),
                Cell::from(Line::from(vec![
                    Span::styled("█".repeat(fill), Style::default().fg(bar_color)),
                    Span::styled("░".repeat(bar_width - fill), Style::default().fg(FAINT)),
                ])),
            ])
            .style(Style::default().fg(FG))
        });

        let title = match state.mode {
            Mode::Baseline => format!(
                " placement comparison ╱ rolling aggressor-off p50 ╱ observed spread {} ",
                state
                    .observed_spread
                    .map(|cycles| format!("{} cyc", comma(cycles)))
                    .unwrap_or_else(|| "waiting".to_string())
            ),
            Mode::Contention => {
                " placement comparison ╱ rolling penalty vs each placement's own off p50 "
                    .to_string()
            }
        };
        let header = Row::new([
            "placement",
            "n",
            "cell p50",
            "off p50",
            if state.mode == Mode::Baseline {
                "Δ lowest"
            } else {
                "Δ off / penalty"
            },
            if state.mode == Mode::Baseline {
                "total cycles"
            } else {
                "penalty scale"
            },
        ])
        .style(Style::default().fg(ACCENT_ALT).add_modifier(Modifier::BOLD));
        let table = Table::new(
            rows,
            [
                Constraint::Length(24),
                Constraint::Length(8),
                Constraint::Length(14),
                Constraint::Length(14),
                Constraint::Length(20),
                Constraint::Min(10),
            ],
        )
        .header(header)
        .column_spacing(1)
        .block(panel(title, BORDER));
        frame.render_widget(table, area);
    }

    pub(crate) fn draw_compact_dashboard(
        &self,
        frame: &mut Frame,
        area: Rect,
        state: Option<&ExperimentState>,
    ) {
        let title = " topology ╱ observed cell ╱ rolling p50 ";
        let Some(state) = state else {
            frame.render_widget(
                waiting_panel(
                    title,
                    "waiting for telemetry metadata and records",
                    "topology and p50 appear after valid frames",
                ),
                area,
            );
            return;
        };

        let inference = placement_name(
            state.inference.as_ref(),
            state.measurement.placement_id.to_string(),
        );
        let requester = state
            .measurement
            .requester
            .as_ref()
            .map(|load| {
                placement_name(
                    state.requester_target.as_ref(),
                    load.target_placement_id
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "unknown".to_string()),
                )
            })
            .unwrap_or_else(|| "off".to_string());
        let mut lines = vec![
            Line::from(Span::styled(
                format!(
                    "{} · {}",
                    mode_label(state.mode),
                    relation_message(state.relation)
                ),
                Style::default()
                    .fg(relation_color(state.relation))
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(vec![
                Span::styled("workload ► ", Style::default().fg(FAINT)),
                Span::styled(inference, Style::default().fg(ACCENT)),
                Span::styled(
                    format!(
                        "   {} ► ",
                        state.requester_label.as_deref().unwrap_or("requester")
                    ),
                    Style::default().fg(FAINT),
                ),
                Span::styled(requester, Style::default().fg(WARNING)),
                Span::styled(
                    if state.mode == Mode::Contention {
                        format!(" / {}", aggressor_index_label(state))
                    } else {
                        String::new()
                    },
                    Style::default().fg(DIM),
                ),
            ]),
        ];
        for region in &state.regions {
            let color = activity_color(region.activity);
            let arena = region
                .active_placement
                .as_ref()
                .unwrap_or(&region.placement);
            lines.push(Line::from(vec![
                Span::styled(
                    if region.activity == Activity::Inactive {
                        "· "
                    } else {
                        "▎ "
                    },
                    Style::default().fg(color),
                ),
                Span::styled(
                    format!("{:<7}", region.region.label),
                    Style::default().fg(color),
                ),
                Span::styled(
                    format!(
                        "{} + {:<8}",
                        format_address(arena.range.start),
                        format_arena_size(arena.range.size)
                    ),
                    Style::default().fg(DIM),
                ),
                Span::styled(
                    format!(" [{}]", region_activity_label(region)),
                    Style::default().fg(color),
                ),
            ]));
        }
        lines.push(Line::from(vec![
            Span::styled("latest ", Style::default().fg(FAINT)),
            Span::styled(
                state
                    .measurement
                    .metrics
                    .execution_cycles
                    .map(comma)
                    .unwrap_or_else(|| "unavailable".to_string()),
                Style::default().fg(FG),
            ),
            separator(),
            Span::styled("off p50 ", Style::default().fg(FAINT)),
            Span::styled(
                optional_cycles(state.baseline.map(|statistics| statistics.p50)),
                Style::default().fg(ACCENT_ALT),
            ),
            separator(),
            Span::styled(
                state
                    .penalty
                    .map(format_penalty)
                    .unwrap_or_else(|| "penalty waiting".to_string()),
                Style::default().fg(penalty_color(state.penalty)),
            ),
        ]));

        let minimum = state
            .comparisons
            .iter()
            .filter_map(PlacementStats::p50)
            .min();
        lines.push(Line::from(Span::styled(
            if state.mode == Mode::Baseline {
                format!(
                    "rolling p50 · preemption possible · aggressor-off spread {}",
                    state
                        .observed_spread
                        .map(|cycles| format!("{} cyc", comma(cycles)))
                        .unwrap_or_else(|| "waiting".to_string())
                )
            } else {
                "rolling p50 · wall cycles mix preemption + contention".to_string()
            },
            Style::default().fg(FAINT),
        )));
        for stats in &state.comparisons {
            let current = state.measurement.placement_id == stats.placement.id;
            let color = if current {
                ACCENT
            } else if stats.observed_best {
                SUCCESS
            } else {
                DIM
            };
            lines.push(Line::from(vec![
                Span::styled(
                    if current { "▎ " } else { "  " },
                    Style::default().fg(ACCENT),
                ),
                Span::styled(
                    format!("{:<7}", placement_label(&stats.placement)),
                    Style::default().fg(color),
                ),
                Span::styled(
                    format!("{:>9}  ", optional_cycles(stats.p50())),
                    Style::default().fg(FG),
                ),
                Span::styled(
                    comparison_change(state.mode, stats, minimum),
                    Style::default().fg(penalty_color(stats.penalty)),
                ),
                Span::styled(
                    if stats.observed_best {
                        " · observed best"
                    } else {
                        ""
                    },
                    Style::default().fg(SUCCESS),
                ),
            ]));
        }

        frame.render_widget(Paragraph::new(lines).block(panel(title, BORDER)), area);
    }

    pub(crate) fn draw_log(&self, frame: &mut Frame, area: Rect) {
        let height = area.height.saturating_sub(2) as usize;
        let visible = self.logs.visible(height);
        let padding = height.saturating_sub(visible.len());
        let mut lines = vec![Line::from(""); padding];
        lines.extend(visible.into_iter().map(|line| {
            let lower = line.to_ascii_lowercase();
            let color = if lower.contains("failed")
                || lower.contains("error")
                || lower.contains("rc=-")
            {
                DANGER
            } else if lower.contains("warn") || lower.contains("drop") || lower.contains("overrun")
            {
                WARNING
            } else if lower.contains("ready") || lower.contains("net rc=0") {
                SUCCESS
            } else {
                DIM
            };
            Line::from(vec![
                Span::styled("▎ ", Style::default().fg(color)),
                Span::styled(line, Style::default().fg(color)),
            ])
        }));

        frame.render_widget(
            Paragraph::new(lines).block(panel(" board log ╱ ASCII recovery ", BORDER)),
            area,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn audit_view_shows_objects_overlaps_and_the_total_as_a_lower_bound() {
        let mut app = audit_app();
        let screen = audit_screen(&mut app);
        for text in [
            "placement audit",
            "objects, largest first",
            "arena",
            "sram1,sram2,sram3",
            "gpdma1.data",
            "mean",
            "total at least +6816 cyc",
            "1 overlap unmeasured",
        ] {
            assert!(screen.contains(text), "missing {text}");
        }
    }

    #[test]
    fn the_cursor_walks_the_objects_and_p_unfolds_the_provenance() {
        let mut app = audit_app();
        assert!(!audit_screen(&mut app).contains("1d8018d5"));
        app.audit_provenance = true;
        assert!(audit_screen(&mut app).contains("image 1d8018d5"));
        app.select_object(1);
        assert_eq!(app.selected_object, 1);
        let screen = audit_screen(&mut app);
        assert!(screen.contains("no requester touches a region this object is in"));
        // the cursor wraps, the way the memory view's region cursor does.
        app.select_object(1);
        assert_eq!(app.selected_object, 0);
    }

    #[test]
    fn the_what_if_pane_renders_its_rows_on_the_audit_screen() {
        let mut app = audit_app();
        app.audit_what_if = true;
        let screen = audit_screen(&mut app);
        assert!(screen.contains("what if it were placed elsewhere"));
        for region in ["sram1", "sram2", "sram3"] {
            assert!(screen.contains(region), "missing {region}");
        }
    }

    /// the reference places both of its objects at run time, and the screen used to answer that nothing competes with them and that the total was complete.
    #[test]
    fn a_run_time_object_shows_its_price_per_region_and_the_total_leaves_it_out() {
        let mut app = audit_app();
        let model = app.audit.as_mut().unwrap();
        model.objects[0].run_time = true;
        model.objects[0].overlaps.clear();
        model.unpriced = 0;
        model.total_low = 0.0;
        let screen = audit_screen(&mut app);
        assert!(screen.contains("placed at run time, so priced per region"));
        assert!(screen.contains("+3741 cyc, 1 of 1 endpoint priced"));
        assert!(!screen.contains("no requester touches a region this object is in"));
        assert!(!screen.contains("every overlap carries a number"));
        assert!(screen.contains("no total, since 1 object is placed at run time"));
    }

    #[test]
    fn a_total_beside_a_run_time_object_says_what_it_leaves_out() {
        let mut app = audit_app();
        app.audit.as_mut().unwrap().objects[1].run_time = true;
        assert_eq!(
            app.audit.as_ref().unwrap().total_text(),
            "total at least +6816 cyc, 1 overlap unmeasured, so no upper bound, and 1 object is placed at run time and not in it"
        );
    }

    #[test]
    fn missing_source_renders_diagnostics_instead_of_a_blank_screen() {
        let options = test_options(
            SourceSpec::File(PathBuf::from(
                "/path/that/does/not/exist/laxity-telemetry.bin",
            )),
            None,
        );
        let mut app = test_app(&options);
        let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        assert!(screen.contains("source error"));
        assert!(screen.contains("source open failed"));
        assert!(screen.contains("logical memory topology"));
        assert!(screen.contains("placement comparison"));
        assert!(screen.contains("board log"));

        let screen_area = Rect::new(0, 0, 120, 34);
        let areas = Layout::vertical([
            Constraint::Length(7),
            Constraint::Min(12),
            Constraint::Length(5),
        ])
        .split(screen_area);
        let dashboard =
            Layout::vertical([Constraint::Min(9), Constraint::Length(9)]).split(areas[1]);
        let upper = Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(dashboard[0]);
        assert_centered(frame.buffer, upper[0], "waiting for placement metadata");
        assert_centered(frame.buffer, upper[1], "waiting for an observed record");
        assert_centered(
            frame.buffer,
            dashboard[1],
            "waiting for comparable experiment cells",
        );
        assert!(screen.contains("latency and arena appear after it"));
        assert!(!screen.contains("header and rec"));
    }

    #[test]
    fn compact_waiting_state_is_complete_and_centered() {
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut app = test_app(&options);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let dashboard = Rect::new(0, 7, 80, 12);

        assert_centered(
            frame.buffer,
            dashboard,
            "waiting for telemetry metadata and records",
        );
    }

    #[test]
    fn status_preserves_record_state_when_the_source_path_is_long() {
        let path = PathBuf::from(
            "/mnt/user-data/uploads/laxity/results/raw/20260909T175908Z-contention-sweep/telemetry.bin",
        );
        for (width, height) in [(80, 24), (120, 34)] {
            let options = test_options(SourceSpec::File(path.clone()), None);
            let mut app = test_app(&options);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let now = Instant::now();
            let frame = terminal
                .draw(|frame| app.draw(frame, Duration::ZERO, now))
                .unwrap();
            let screen: String = frame
                .buffer
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();

            assert!(screen.contains("record replay only"), "width {width}");
            assert!(screen.contains('…'), "width {width}");
            assert!(screen.contains("telemetry.bin"), "width {width}");
        }
    }

    #[test]
    fn simulated_header_shows_profile_and_unmissable_origin_badge() {
        let options = test_options(
            SourceSpec::File(PathBuf::from("/missing")),
            Some(PathBuf::from("recordings/telemetry-1789445000.bin")),
        );
        let mut app = App::with_device(&options, profile::virtual_generic().unwrap());
        app.source = Input::Udp {
            socket: UdpSocket::bind(("127.0.0.1", 0)).unwrap(),
            port: 50_505,
            peer: None,
        };
        install_origin(&mut app, true);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let row: String = (0..80)
            .filter_map(|x| frame.buffer.cell((x, 2)))
            .map(|cell| cell.symbol())
            .collect();

        assert!(row.contains("udp 0.0.0.0:50505"));
        assert!(row.contains("profile virtual-generic"));
        assert!(row.contains("SIMULATED"));

        let cells: Vec<_> = (0..80).filter_map(|x| frame.buffer.cell((x, 2))).collect();
        let badge = cells
            .windows("SIMULATED".len())
            .find(|window| {
                window.iter().map(|cell| cell.symbol()).collect::<String>() == "SIMULATED"
            })
            .unwrap();
        assert!(badge.iter().all(|cell| cell.fg == Color::Black));
        assert!(badge.iter().all(|cell| cell.bg == DANGER));
        assert!(badge
            .iter()
            .all(|cell| cell.modifier.contains(Modifier::BOLD)));
    }

    #[test]
    fn real_header_has_no_origin_or_profile_field() {
        let options = test_options(SourceSpec::File(PathBuf::from("real.bin")), None);
        let mut app = test_app(&options);
        install_origin(&mut app, false);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let row: String = (0..80)
            .filter_map(|x| frame.buffer.cell((x, 2)))
            .map(|cell| cell.symbol())
            .collect();

        assert!(!row.contains("SIMULATED"));
        assert!(!row.contains("profile"));
    }

    #[test]
    fn zero_cycle_median_renders_without_dividing_by_zero() {
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut app = test_app(&options);
        install_placements(&mut app, vec![raw_placement(3, 0, "SRAM3", 0x2004_0000)]);
        observe_record(&mut app, test_record(1, 3, 0, 0));
        let current = observe_record(&mut app, test_record(2, 3, 3, 1));
        app.display_state = Some(ExperimentState::from_model(
            &app.device,
            &app.measurements,
            current,
        ));
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let now = Instant::now();

        terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
    }

    #[test]
    fn measured_banks_fit_an_eighty_by_twenty_four_terminal() {
        let mut app = populated_app();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        for name in ["SRAM1", "SRAM2", "SRAM3"] {
            assert!(screen.contains(name), "missing {name}");
        }
        assert!(screen.contains("SAME REGION"));
        assert!(screen.contains("0x20002000"));
        assert!(screen.contains("observed best"));
        assert!(!screen.contains("SRAM1c"));
    }

    #[test]
    fn memory_view_renders_address_slabs_and_requester_flow_at_eighty_by_twenty_four() {
        let mut app = populated_app();
        app.view = View::Memory;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        for text in ["logical address slabs", "SRAM1", "0x20000000", "GPDMA1"] {
            assert!(screen.contains(text), "missing {text}");
        }
        assert!(screen.contains("physical interconnect unavailable"));
    }

    #[test]
    fn memory_view_accepts_an_arbitrary_non_stm32_profile() {
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut app = App::with_device(&options, profile::virtual_generic().unwrap());
        app.view = View::Memory;
        let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        for text in ["Virtual generic target", "MEM-A", "MEM-B", "MEM-C"] {
            assert!(screen.contains(text), "missing {text}");
        }
        assert!(screen.contains("p50 unavailable"));
        assert!(!screen.contains("SRAM"));
    }

    #[test]
    fn wide_layout_shows_topology_current_cell_and_comparison() {
        let mut app = populated_app();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        for text in [
            "logical memory topology",
            "current observed cell",
            "placement comparison",
            "SAME REGION",
            "0x20002000",
            "+17,516 cyc / +5.46%",
            "observed best",
        ] {
            assert!(screen.contains(text), "missing {text}");
        }
    }

    #[test]
    fn wide_layout_threshold_keeps_the_current_cell_evidence_visible() {
        let mut app = populated_app();
        let mut terminal =
            Terminal::new(TestBackend::new(WIDE_MIN_WIDTH, WIDE_MIN_HEIGHT)).unwrap();
        let now = Instant::now();
        let frame = terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap();
        let screen: String = frame
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();

        for text in [
            "p50 penalty",
            "requester proof",
            "preemption + contention",
            "p50 windows retain",
        ] {
            assert!(screen.contains(text), "missing {text}");
        }
    }
}
