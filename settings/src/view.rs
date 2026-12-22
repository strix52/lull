//! The one screen of the window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName as ExtraIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar,
    h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, ExternalPaths, FontWeight, ObjectFit, RenderImage, ScrollHandle,
    SharedString, Window, div, img, px, relative,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

use crate::dialog;
use crate::link::{Command, Link, Snapshot};
use crate::protocol::*;
use crate::thumbnail;

const REFRESH: Duration = Duration::from_millis(500);
/// Thumbnails cost memory, so a very large folder shows only its first videos.
const MAX_CLIPS: usize = 60;
const CLIP: (f32, f32) = (136., 77.);
/// From this width, the last two sections stand side by side, so that a
/// maximized window shows everything.
const TWO_COLUMNS: f32 = 1000.;

/// `None` in the map means that Windows has no thumbnail for the file.
type Thumbnails = HashMap<PathBuf, Option<Arc<RenderImage>>>;

#[derive(Clone, Copy)]
enum Pick {
    Video,
    Folder,
    Program,
}

pub struct View {
    now: Snapshot,
    error: Option<SharedString>,
    /// True while a system file dialog is open.
    picking: bool,
    /// The current video, large. Only one is kept.
    hero: Option<(PathBuf, Option<Arc<RenderImage>>)>,
    clips: Thumbnails,
    loading: bool,
    scroll: ScrollHandle,
}

impl View {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let read = cx.background_executor().spawn(async { Snapshot::read() });
                let now = read.await;
                if this.update(cx, |this, cx| this.show(now, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            now: Snapshot::read(),
            error: None,
            picking: false,
            hero: None,
            clips: HashMap::new(),
            loading: false,
            scroll: ScrollHandle::new(),
        };
        this.load_thumbnail(cx);
        this
    }

    fn show(&mut self, now: Snapshot, cx: &mut Context<Self>) {
        if self.now != now {
            self.now = now;
            self.load_thumbnail(cx);
            cx.notify();
        }
    }

    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { (command.run(), Snapshot::read()) });
        cx.spawn(async move |this, cx| {
            let (result, now) = work.await;
            this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(error.into());
                    cx.notify();
                }
                this.show(now, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Loads one missing thumbnail, then the next: the large one first.
    fn load_thumbnail(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let shown = &self.now.videos[..self.now.videos.len().min(MAX_CLIPS)];
        self.clips.retain(|path, _| shown.contains(path));
        let current = self.now.status.video.as_ref();
        let hero =
            current.filter(|path| self.hero.as_ref().is_none_or(|(shown, _)| shown != *path));
        let large = hero.is_some();
        let Some(path) = hero
            .or_else(|| shown.iter().find(|path| !self.clips.contains_key(*path)))
            .cloned()
        else {
            return;
        };
        self.loading = true;
        let work = cx.background_executor().spawn(async move {
            let (width, height) = if large { (640, 360) } else { (256, 144) };
            let image = thumbnail::load(&path, width, height);
            (path, image)
        });
        cx.spawn(async move |this, cx| {
            let (path, image) = work.await;
            this.update(cx, |this, cx| {
                this.loading = false;
                if large {
                    this.hero = Some((path, image));
                } else {
                    this.clips.insert(path, image);
                }
                this.load_thumbnail(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        self.error = None;
        cx.notify();
        let owner = unsafe { GetActiveWindow() }.0 as isize;
        let video = self.now.status.video.clone();
        let folder = self.now.folder.clone();
        let work = cx.background_executor().spawn(async move {
            // The dialog needs a single-threaded apartment of its own.
            std::thread::spawn(move || {
                let owner = HWND(owner as *mut _);
                let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
                let picked = match pick {
                    Pick::Video => dialog::choose_video(owner, video.as_deref()),
                    Pick::Folder => dialog::choose_folder(owner, folder.as_deref()),
                    Pick::Program => dialog::choose_program(owner),
                };
                if initialized {
                    unsafe { CoUninitialize() };
                }
                picked.map_err(|error| error.message())
            })
            .join()
            .unwrap_or_else(|_| Err("The file dialog failed.".into()))
        });
        cx.spawn(async move |this, cx| {
            let picked = work.await;
            this.update(cx, |this, cx| {
                this.picking = false;
                match picked {
                    Ok(Some(path)) => this.picked(pick, &path, cx),
                    Ok(None) => {}
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn picked(&mut self, pick: Pick, path: &Path, cx: &mut Context<Self>) {
        let command = match pick {
            Pick::Video => Command::path(COPY_VIDEO, path),
            Pick::Folder => Command::path(COPY_PLAYLIST, path),
            Pick::Program => {
                let Some(name) = path.file_name() else {
                    return;
                };
                let listed = name.to_string_lossy().to_lowercase();
                // The command is a toggle: do not remove a listed program.
                if self.now.config.pause_apps.contains(&listed) {
                    return;
                }
                Command::Text(COPY_TOGGLE_APP, name.to_owned())
            }
        };
        self.run(command, cx);
    }

    fn dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if let Some(path) = paths.paths().first()
            && self.ready()
        {
            let pick = if path.is_dir() {
                Pick::Folder
            } else {
                Pick::Video
            };
            self.picked(pick, path, cx);
        }
    }

    fn ready(&self) -> bool {
        self.now.link == Link::Ready
    }

    fn status_text(&self) -> &'static str {
        match self.now.link {
            Link::NotRunning => return "Sundown is not running",
            Link::TooOld => return "An older Sundown is running. Exit it and start Sundown again.",
            Link::Ready => {}
        }
        let status = &self.now.status;
        match status.state {
            State::Playing => "Playing",
            State::Failed => "Sundown cannot play this video. Choose another one.",
            State::Idle if status.video.is_none() => "Choose a video, or drop one here",
            State::Idle => "Waiting for the desktop",
            State::Paused => match status.reason.as_str() {
                "manual" => "Paused",
                "covered" => "Paused while windows cover the desktop",
                "energy saver" => "Paused while Energy Saver is on",
                "app rule" => "Paused for the program in front",
                _ => "Paused while the screen is off or locked",
            },
        }
    }

    fn hero(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let video = self.now.status.video.as_deref();
        let image = self
            .hero
            .as_ref()
            .filter(|(path, _)| Some(path.as_path()) == video)
            .and_then(|(_, image)| image.clone());
        let name = match video {
            Some(path) => file_name(path),
            None => "No video yet".into(),
        };
        let ready = self.ready();
        let dot = match (self.now.link, self.now.status.state) {
            (Link::Ready, State::Playing) => cx.theme().success,
            (Link::Ready, State::Failed) => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        };
        let paused = self.now.config.paused;

        let choose = Button::new("choose-video")
            .icon(IconName::FolderOpen)
            .label("Choose video…")
            .disabled(self.picking)
            .on_click(cx.listener(|this, _, _, cx| this.pick(Pick::Video, cx)));
        let pause = Button::new("pause")
            .outline()
            .icon(if paused {
                IconName::Play
            } else {
                IconName::Pause
            })
            .label(if paused { "Resume" } else { "Pause" })
            .disabled(video.is_none() || self.now.status.state == State::Failed)
            .on_click(cx.listener(|this, _, _, cx| this.run(Command::Id(ID_PAUSE), cx)));
        let start = Button::new("start")
            .primary()
            .icon(IconName::Play)
            .label("Start Sundown")
            .on_click(cx.listener(|this, _, _, cx| this.run(Command::Start, cx)));

        h_flex()
            .gap_5()
            .items_center()
            .child(
                picture(image, cx)
                    .w(px(288.))
                    .h(px(162.))
                    .flex_none()
                    .rounded_lg(),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(div().size_2().flex_none().rounded_full().bg(dot))
                                    .child(div().min_w_0().child(self.status_text())),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .when(ready, |row| {
                                row.child(if video.is_none() {
                                    choose.primary()
                                } else {
                                    choose.outline()
                                })
                                .child(pause)
                            })
                            .when(self.now.link == Link::NotRunning, |row| row.child(start)),
                    ),
            )
    }

    fn clip(&self, index: usize, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        let current = self.now.status.video.as_deref() == Some(path);
        let name = file_name(path);
        let target = path.to_path_buf();
        let image = self.clips.get(path).cloned().flatten();
        let border = if current {
            cx.theme().primary
        } else {
            cx.theme().transparent
        };
        Button::new(("clip", index))
            .ghost()
            .selected(current)
            .accessibility_label(name.clone())
            .tooltip(name.clone())
            .flex_none()
            .h_auto()
            .p_1()
            .child(
                v_flex()
                    .gap_1()
                    .w(px(CLIP.0))
                    .child(
                        div()
                            .p(px(2.))
                            .rounded_lg()
                            .border_2()
                            .border_color(border)
                            .child(picture(image, cx).w_full().h(px(CLIP.1)).rounded_md()),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_1()
                            .text_xs()
                            .truncate()
                            .when(!current, |name| {
                                name.text_color(cx.theme().muted_foreground)
                            })
                            .child(name),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.run(Command::path(COPY_VIDEO, &target), cx);
            }))
            .into_any_element()
    }

    fn folder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.now.config.playlist.is_some();
        let count = self.now.videos.len();
        let title: SharedString = match &self.now.folder {
            Some(folder) => format!("Videos in {}", file_name(folder)).into(),
            None => "Videos".into(),
        };
        let clips: Vec<_> = self
            .now
            .videos
            .iter()
            .take(MAX_CLIPS)
            .enumerate()
            .map(|(index, path)| self.clip(index, path, cx))
            .collect();
        let folder = self.now.folder.clone();
        let minutes = self.now.config.playlist_minutes;
        let interval: SharedString = INTERVALS
            .iter()
            .find(|(value, _)| *value == minutes)
            .map_or_else(
                || format!("Every {minutes} minutes").into(),
                |(_, text)| (*text).into(),
            );
        let view = cx.entity();

        section(title, cx)
            .when(!clips.is_empty(), |section| {
                section.child(
                    h_flex()
                        .id("clips")
                        .gap_1()
                        .mx(px(-6.))
                        .pb_2()
                        .overflow_x_scroll()
                        .children(clips),
                )
            })
            .when(count > MAX_CLIPS, |section| {
                section.child(hint(
                    format!("Showing the first {MAX_CLIPS} of {count} videos."),
                    cx,
                ))
            })
            .child(row(
                "Play these videos in turn",
                "Sundown changes the wallpaper for you.",
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(on, |controls| {
                        controls
                            .child(
                                Button::new("interval")
                                    .outline()
                                    .small()
                                    .label(interval)
                                    .dropdown_caret(true)
                                    .dropdown_menu(move |mut menu, window, _| {
                                        for (index, (value, text)) in INTERVALS.iter().enumerate() {
                                            let id = ID_INTERVALS + index as u32;
                                            menu = menu.item(
                                                PopupMenuItem::new(*text)
                                                    .checked(*value == minutes)
                                                    .on_click(window.listener_for(
                                                        &view,
                                                        move |this: &mut Self, _, _, cx| {
                                                            this.run(Command::Id(id), cx);
                                                        },
                                                    )),
                                            );
                                        }
                                        menu
                                    }),
                            )
                            .child(
                                Button::new("next")
                                    .outline()
                                    .small()
                                    .icon(ExtraIcon::SkipForward)
                                    .label("Next")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run(Command::Id(ID_NEXT), cx);
                                    })),
                            )
                    })
                    .child(
                        Switch::new("playlist")
                            .checked(on)
                            .accessibility_label("Play these videos in turn")
                            .disabled(folder.is_none() || (count == 0 && !on))
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                let command = match &folder {
                                    Some(folder) if *on => Command::path(COPY_PLAYLIST, folder),
                                    _ => Command::Id(ID_PLAYLIST_OFF),
                                };
                                this.run(command, cx);
                            })),
                    ),
                cx,
            ))
            .child(row(
                "Use another folder",
                "Its videos appear above and play in turn.",
                Button::new("choose-folder")
                    .outline()
                    .small()
                    .icon(IconName::Folder)
                    .label("Choose folder…")
                    .disabled(self.picking)
                    .on_click(cx.listener(|this, _, _, cx| this.pick(Pick::Folder, cx))),
                cx,
            ))
    }

    fn pausing(&self, cx: &mut Context<Self>) -> Div {
        let apps = &self.now.config.pause_apps;
        let recent = self
            .now
            .status
            .last_app
            .clone()
            .filter(|name| !apps.contains(name));
        let view = cx.entity();
        let chips: Vec<_> = apps
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let target = name.clone();
                Button::new(("app", index))
                    .outline()
                    .small()
                    .label(name.clone())
                    .child(Icon::new(IconName::Close).xsmall())
                    .accessibility_label(format!("Remove {name}"))
                    .tooltip("Remove")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run(Command::Text(COPY_TOGGLE_APP, target.clone().into()), cx);
                    }))
            })
            .collect();

        section("Pause".into(), cx)
            .child(hint(
                "Sundown always pauses when windows cover the desktop, and when the screen is \
                 locked or off.",
                cx,
            ))
            .child(row(
                "While Energy Saver is on",
                "Also for Battery Saver.",
                Switch::new("saver")
                    .checked(self.now.config.pause_on_energy_saver)
                    .accessibility_label("Pause while Energy Saver is on")
                    .on_change(cx.listener(|this, _, _, cx| this.run(Command::Id(ID_SAVER), cx))),
                cx,
            ))
            .child(row(
                "While I use these programs",
                "Sundown pauses when one of them is in front.",
                Button::new("add-app")
                    .outline()
                    .small()
                    .icon(IconName::Plus)
                    .label("Add")
                    .dropdown_caret(true)
                    .disabled(self.picking)
                    .dropdown_menu(move |mut menu, window, _| {
                        if let Some(name) = recent.clone() {
                            let text = format!("{name} (last used)");
                            menu = menu.item(PopupMenuItem::new(text).on_click(
                                window.listener_for(&view, move |this: &mut Self, _, _, cx| {
                                    let text = name.clone().into();
                                    this.run(Command::Text(COPY_TOGGLE_APP, text), cx);
                                }),
                            ));
                        }
                        menu.item(PopupMenuItem::new("Choose a program…").on_click(
                            window.listener_for(&view, |this: &mut Self, _, _, cx| {
                                this.pick(Pick::Program, cx);
                            }),
                        ))
                    }),
                cx,
            ))
            .when(!chips.is_empty(), |section| {
                section.child(h_flex().gap_2().flex_wrap().children(chips))
            })
    }

    fn system(&self, cx: &mut Context<Self>) -> Div {
        let can_restore = self.now.config.original_wallpaper.is_some();
        section("Windows".into(), cx)
            .child(row(
                "Start with Windows",
                "Sundown starts when you sign in.",
                Switch::new("autostart")
                    .checked(self.now.autostart)
                    .accessibility_label("Start with Windows")
                    .on_change(
                        cx.listener(|this, _, _, cx| this.run(Command::Id(ID_AUTOSTART), cx)),
                    ),
                cx,
            ))
            .child(row(
                "Matching still wallpaper",
                if self.now.status.can_capture {
                    "Makes the current frame your Windows wallpaper, for when Sundown is not running."
                } else {
                    "Available while the video plays or has just paused."
                },
                h_flex()
                    .gap_2()
                    .when(can_restore, |controls| {
                        controls.child(
                            Button::new("restore")
                                .ghost()
                                .small()
                                .label("Restore mine")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run(Command::Id(ID_RESTORE), cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("still")
                            .outline()
                            .small()
                            .icon(ExtraIcon::Image)
                            .label("Use this frame")
                            .disabled(!self.now.status.can_capture)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run(Command::Id(ID_STILL), cx);
                            })),
                    ),
                cx,
            ))
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.ready();
        let error = self.error.clone();
        let wide = window.viewport_size().width >= px(TWO_COLUMNS);
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child(div().text_sm().child("Sundown")))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("page")
                            .size_full()
                            .track_scroll(&self.scroll)
                            .overflow_y_scroll()
                            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                                style.bg(cx.theme().drop_target)
                            })
                            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                                this.dropped(paths, cx);
                            }))
                            .child(
                                v_flex()
                                    .w_full()
                                    .max_w(px(if wide { 1160. } else { 840. }))
                                    .mx_auto()
                                    .p_6()
                                    .gap_8()
                                    .child(self.hero(cx))
                                    .when_some(error, |page, error| {
                                        page.child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().danger)
                                                .child(error),
                                        )
                                    })
                                    .when(ready, |page| {
                                        let rules = if wide {
                                            h_flex().items_start()
                                        } else {
                                            v_flex()
                                        };
                                        page.child(self.folder(cx)).child(
                                            rules
                                                .w_full()
                                                .gap_8()
                                                .child(
                                                    self.pausing(cx)
                                                        .when(wide, |half| half.flex_1().min_w_0()),
                                                )
                                                .child(
                                                    self.system(cx)
                                                        .when(wide, |half| half.flex_1().min_w_0()),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

fn file_name(path: &Path) -> SharedString {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
        .into()
}

/// A thumbnail, or a film icon while there is none.
fn picture(image: Option<Arc<RenderImage>>, cx: &Context<View>) -> Div {
    let frame = div()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(cx.theme().muted);
    match image {
        // GPUI clips children to a rectangle, so the image rounds itself.
        Some(image) => frame.child(
            img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded_md(),
        ),
        None => frame.child(
            Icon::new(ExtraIcon::Film)
                .large()
                .text_color(cx.theme().muted_foreground),
        ),
    }
}

fn section(title: SharedString, cx: &Context<View>) -> Div {
    v_flex().w_full().gap_3().child(
        div()
            .pb_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .child(title),
    )
}

fn hint(text: impl Into<SharedString>, cx: &Context<View>) -> Div {
    div()
        .text_sm()
        .line_height(relative(1.4))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn row(
    title: &'static str,
    detail: &'static str,
    control: impl IntoElement,
    cx: &Context<View>,
) -> Div {
    h_flex()
        .w_full()
        .gap_4()
        .items_center()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child(title))
                .child(hint(detail, cx)),
        )
        .child(div().flex_none().child(control))
}
