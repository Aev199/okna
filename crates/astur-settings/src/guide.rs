//! Guided setup writes through the same validated snapshot as the native fallback.
use super::{egui, sys, App, MainKey, PathBuf, RichText, StatusBar, Ui};
use astur_config::first_run::{FirstRunSettings, SettingsSnapshot};
use astur_config::WorkspaceAnchor;

const STEPS: [&str; 6] = [
    "Перед началом",
    "Как расположены экраны",
    "Переключение пространств",
    "Поведение окон",
    "Попробуйте переключение",
    "Проверка и запуск",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plan {
    Current,
    Local,
    Right,
    Left,
}

pub(super) struct Guide {
    snapshot: SettingsSnapshot,
    draft: FirstRunSettings,
    step: usize,
    plan: Plan,
    startup: bool,
    screens: u32,
    active: [usize; 2],
    error: String,
    confirm: bool,
}

impl Guide {
    fn open(paths: &[PathBuf; 2], startup: bool) -> Result<Self, String> {
        let snapshot = SettingsSnapshot::read(paths[0].clone(), paths[1].clone())?;
        let mut guide = Self {
            draft: snapshot.settings().clone(),
            snapshot,
            step: 0,
            startup,
            plan: Plan::Current,
            screens: sys::screens(),
            active: [0; 2],
            error: String::new(),
            confirm: false,
        };
        if !paths[0].exists() {
            guide.choose(if guide.screens == 2 {
                Plan::Right
            } else {
                Plan::Local
            });
        }
        Ok(guide)
    }

    fn choose(&mut self, plan: Plan) {
        self.plan = plan;
        self.active = [0; 2];
        self.confirm = false;
        self.draft = self.snapshot.settings().clone();
        if plan == Plan::Current {
            return;
        }
        let mut preset = FirstRunSettings::two_independent_displays();
        if plan == Plan::Left {
            preset.anchor = WorkspaceAnchor::Left;
        } else if plan == Plan::Local {
            preset.per_monitor = true;
            preset.anchor = WorkspaceAnchor::Primary;
            preset.workspaces = 4;
            preset.keys = vec![49, 50, 51, 52];
        }
        self.draft = preset;
    }

    fn dual(&self) -> bool {
        matches!(self.plan, Plan::Left | Plan::Right)
    }

    fn modifier(&self) -> &'static str {
        match self.draft.modifier {
            MainKey::LAlt => "Левый Alt",
            MainKey::Win => "Win",
            MainKey::CtrlWin => "Ctrl + Win",
            MainKey::WinAlt => "Win + Alt",
            MainKey::Alt => "Любой Alt",
            MainKey::CapsLock => "Caps Lock",
        }
    }

    fn save(&self) -> Result<(), String> {
        if self.dual() && sys::screens() != 2 {
            return Err("Проверьте подключение двух экранов или выберите режим по фокусу.".into());
        }
        let path = self.snapshot.path();
        if path.is_file() && self.snapshot.settings() != &self.draft {
            let backup = path.with_file_name("okna.before-guide.conf");
            std::fs::copy(path, backup)
                .map_err(|e| format!("Не удалось создать резервную копию. {e}"))?;
        }
        self.snapshot.finish_guide(&self.draft)?;
        Ok(())
    }

    fn demo(&mut self, ui: &mut Ui) {
        let key = self.modifier();
        if !self.dual() {
            ui.label(format!(
                "Клавиши в порядке нумерации • {}",
                self.draft.workspace_keys_text()
            ));
            if self.draft.per_monitor {
                ui.label("Выберите окно на нужном экране. Команда меняет пространство только там.");
            } else {
                ui.label("В общем режиме номера распределяются по экранам по очереди.");
            }
            ui.label(format!(
                "После запуска удерживайте {key} и нажмите одну из назначенных клавиш."
            ));
        } else {
            ui.label("Нажмите кнопки ниже. Меняется только выбранный экран. Это пример, реальные окна останутся на месте.");
            ui.add_space(14.0);
            ui.columns(2, |cols| {
                for (side, col) in cols.iter_mut().enumerate() {
                    let start = if side == usize::from(self.plan == Plan::Right) {
                        1
                    } else {
                        6
                    };
                    col.group(|ui| {
                        ui.set_min_width(ui.available_width());
                        ui.strong(["Левый экран", "Правый экран"][side]);
                        ui.heading(format!("{} + {}", key, start + self.active[side]));
                        ui.horizontal_wrapped(|ui| {
                            for slot in 0..4 {
                                if ui
                                    .selectable_label(
                                        self.active[side] == slot,
                                        (start + slot).to_string(),
                                    )
                                    .clicked()
                                {
                                    self.active[side] = slot;
                                }
                            }
                        });
                    });
                }
            });
        }
        ui.add_space(16.0);
        ui.label(format!(
            "Перенос окна • {key} + Shift + клавиша пространства. Работает и без тайлинга."
        ));
        if self.draft.launcher_enabled {
            ui.label(format!(
                "Поиск приложений • {key} + пробел. Попробуйте ввести «кальк» после запуска."
            ));
        }
        if self.draft.bar == StatusBar::Legacy {
            ui.label("На панели можно щёлкнуть по пространству или прокрутить колесо мыши.");
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 12.0;
        match self.step {
            0 => {
                ui.label("Настроим рабочее место за несколько шагов. Вы сможете вернуться к любому шагу. Изменения запишутся только в конце.");
                ui.label("Сохраните документы и закройте Astur. Для первой проверки откройте обычные тестовые окна, например Блокнот и Проводник.");
                ui.strong(format!("Windows видит экранов • {}", self.screens));
                ui.label("Если используете два монитора, выберите в Windows режим «Расширить» и проверьте, что их расположение совпадает с реальным.");
                ui.label(format!(
                    "Файл настроек • {}",
                    self.snapshot.path().display()
                ));
                if self.startup {
                    ui.label("Пока мастер открыт, Okna не управляет окнами. При отмене программа завершится.");
                } else {
                    ui.label("Схема экранов применяется сразу. Автоматическая раскладка при запуске изменится со следующего старта.");
                }
            }
            1 => {
                ui.label("Пространство — группа окон. Вы сами выбираете, какие приложения в ней открыть.");
                for (plan, title) in [
                    (Plan::Right, "Два экрана • 1–4 справа, 6–9 слева"),
                    (Plan::Left, "Два экрана • 1–4 слева, 6–9 справа"),
                    (
                        Plan::Local,
                        "Один или несколько экранов • 1–4 на экране с фокусом",
                    ),
                    (Plan::Current, "Сохранить текущую схему и назначения клавиш"),
                ] {
                    if ui.radio(self.plan == plan, title).clicked() && self.plan != plan {
                        self.choose(plan);
                    }
                }
                if self.screens != 2 {
                    ui.label("Для независимой адресации подключите ровно два экрана рядом. Для вертикального расположения выберите режим по фокусу.");
                }
                ui.label("При смене схемы мастер заново предложит клавиши и поведение окон. Основной монитор Windows менять не нужно.");
            }
            2 => {
                ui.label("Удерживайте выбранную клавишу и нажимайте клавишу пространства.");
                if self.plan == Plan::Current {
                    ui.label("Текущая схема сохранит модификатор. Для переназначения с пробным периодом откройте раздел «Сочетания».");
                } else {
                    ui.radio_value(
                        &mut self.draft.modifier,
                        MainKey::WinAlt,
                        "Win + Alt • удобно одной рукой, сохраняет обычный Alt",
                    );
                    ui.radio_value(
                        &mut self.draft.modifier,
                        MainKey::LAlt,
                        "Левый Alt • зарезервирован для Okna",
                    );
                    ui.radio_value(
                        &mut self.draft.modifier,
                        MainKey::Alt,
                        "Любой Alt • остальные сочетания проходят в приложение",
                    );
                    ui.radio_value(
                        &mut self.draft.modifier,
                        MainKey::CtrlWin,
                        "Ctrl + Win • оставляет Alt для меню программ",
                    );
                }
                ui.strong(format!(
                    "{}  ·  {}",
                    self.modifier(),
                    self.draft.workspace_keys_text()
                ));
                if self.dual() {
                    ui.label("В списке чередуются экраны. На следующем этапе с примером вы увидите кнопки каждого экрана.");
                }
            }
            3 => {
                ui.checkbox(
                    &mut self.draft.start_tiled,
                    "Автоматически раскладывать окна при запуске",
                );
                ui.label("Оставьте выключенным для свободного размещения чертежей и палитр. Включите для автоматического деления экрана.");
                ui.checkbox(
                    &mut self.draft.cursor_follows_focus,
                    "Перемещать курсор за фокусом",
                );
                ui.label("При выключенной опции курсор останется на месте, хотя ввод может перейти в другое окно.");
                ui.checkbox(
                    &mut self.draft.launcher_enabled,
                    "Включить поиск приложений",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Панель пространств");
                    ui.radio_value(&mut self.draft.bar, StatusBar::Legacy, "Встроенная");
                    ui.radio_value(&mut self.draft.bar, StatusBar::Off, "Скрыть");
                });
                if matches!(self.draft.bar, StatusBar::Rsb | StatusBar::Yasb) {
                    ui.label("Сейчас выбрана внешняя панель. Она устанавливается отдельно.");
                }
            }
            4 => self.demo(ui),
            _ => {
                let state = |v: bool| if v { "да" } else { "нет" };
                let scheme = match self.plan {
                    Plan::Right => "1–4 справа, 6–9 слева",
                    Plan::Left => "1–4 слева, 6–9 справа",
                    Plan::Local => "1–4 на экране с фокусом",
                    Plan::Current => "Текущая схема",
                };
                ui.strong(format!("{scheme}  ·  {}", self.modifier()));
                ui.label(format!(
                    "Тайлинг • {}     Курсор за фокусом • {}     Поиск • {}",
                    state(self.draft.start_tiled),
                    state(self.draft.cursor_follows_focus),
                    state(self.draft.launcher_enabled)
                ));
                ui.label(format!("Панель • {}", self.draft.bar.name()));
                ui.label("Сначала переключите пространство и вернитесь обратно. Затем перенесите тестовое окно. Для выхода выберите «Выход» в меню значка Okna.");
                if self.snapshot.path().exists() && self.snapshot.settings() != &self.draft {
                    ui.label("Предыдущая конфигурация останется в okna.before-guide.conf до следующего изменения через мастер.");
                }
                if self.draft.workspaces < self.snapshot.settings().workspaces
                    && self.snapshot.path().exists()
                {
                    ui.checkbox(&mut self.confirm, "Уменьшить число пространств. Окна удалённых пространств могут объединиться с первым.");
                }
                ui.label("Мастер можно открыть снова на главной странице настроек.");
            }
        }
    }

    fn draw(&mut self, ctx: &egui::Context) -> Option<bool> {
        let mut result = None;
        self.screens = sys::screens();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.strong("OKNA    /    ПЕРВАЯ НАСТРОЙКА");
                ui.label(format!("Шаг {} из {}", self.step + 1, STEPS.len()));
            });
            ui.add_space(8.0);
            ui.add(egui::ProgressBar::new(
                (self.step + 1) as f32 / STEPS.len() as f32,
            ));
            ui.add_space(14.0);
            ui.heading(STEPS[self.step]);
            ui.add_space(12.0);
            egui::ScrollArea::vertical()
                .id_salt(self.step)
                .auto_shrink([false; 2])
                .max_height((ui.available_height() - 98.0).max(100.0))
                .show(ui, |ui| self.page(ui));
            ui.separator();
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.error);
            }
            let last = self.step + 1 == STEPS.len();
            let blocked = last
                && self.snapshot.path().exists()
                && self.draft.workspaces < self.snapshot.settings().workspaces
                && !self.confirm;
            ui.horizontal(|ui| {
                if ui.button("Отмена").clicked() {
                    result = Some(false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = if !last {
                        "Далее  →"
                    } else if self.startup {
                        "Сохранить и запустить Okna"
                    } else {
                        "Сохранить и открыть настройки"
                    };
                    if ui
                        .add_enabled(!blocked, egui::Button::new(RichText::new(button).strong()))
                        .clicked()
                    {
                        if self.step == 1 && self.dual() && self.screens != 2 {
                            self.error =
                                "Windows должна видеть два экрана. Проверьте режим «Расширить»."
                                    .into();
                        } else if last {
                            match self.save() {
                                Ok(()) => result = Some(true),
                                Err(e) => self.error = e,
                            }
                        } else {
                            self.error.clear();
                            self.step += 1;
                        }
                    }
                    if self.step > 0 && ui.button("←  Назад").clicked() {
                        self.error.clear();
                        self.step -= 1;
                    }
                });
            });
        });
        result
    }
}

impl App {
    pub(super) fn start_guide(&mut self, startup: bool) {
        self.flush();
        if self.error.is_some() || self.trial.is_some() {
            return;
        }
        match Guide::open(&self.paths, startup) {
            Ok(guide) => self.guide = Some(guide),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn draw_guide(&mut self, ctx: &egui::Context) {
        let guide = self.guide.as_mut().unwrap();
        if let Some(saved) = guide.draw(ctx) {
            if guide.startup {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if saved {
                *self = App::load(self.paths.clone());
            } else {
                self.guide = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_walkthrough_preserves_unrelated_settings() {
        let dir = std::env::temp_dir().join(format!("okna-walkthrough-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = [dir.join("okna.conf"), dir.join("navbar.conf")];
        std::fs::write(&paths[0], "# mine\nouter_gap = 17\n").unwrap();
        std::fs::write(&paths[1], "# bar\n").unwrap();
        let mut guide = Guide::open(&paths, false).unwrap();
        let ctx = egui::Context::default();
        for plan in [Plan::Left, Plan::Right, Plan::Current, Plan::Local] {
            guide.choose(plan);
            for step in 0..STEPS.len() {
                guide.step = step;
                let _ = ctx.run(Default::default(), |ctx| {
                    assert_eq!(guide.draw(ctx), None);
                });
            }
        }
        assert_eq!(
            std::fs::read_to_string(&paths[0]).unwrap(),
            "# mine\nouter_gap = 17\n"
        );
        guide.save().unwrap();
        let loaded = Guide::open(&paths, false).unwrap();
        assert_eq!(loaded.draft, guide.draft);
        assert!(std::fs::read_to_string(&paths[0])
            .unwrap()
            .contains("outer_gap = 17"));
        assert_eq!(std::fs::read_to_string(&paths[1]).unwrap(), "# bar\n");
        assert_eq!(
            std::fs::read_to_string(dir.join("okna.before-guide.conf")).unwrap(),
            "# mine\nouter_gap = 17\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
