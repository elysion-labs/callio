//! Devices, sound, when to talk, the account, and the version.

use std::time::Duration;

use nsh_core::prelude::*;

use super::{account, version};
use crate::{
    platform::{self, HAS_TALK_KEYS, TalkKey},
    preferences::{Denoise, Echo, ShareQuality, TalkMode},
    session::{Session, Tab},
    ui::{self, Icon, Variant, motion},
};

const PERCENT: (u8, u8, u8) = (0, 200, 5);

pub(crate) fn settings(session: Session) -> AnyElement {
    // On a phone, the panel grows from the lower edge. With a height that follows the
    // tab, the tabs would jump away from the finger.
    let steady = !is_desktop();
    let room = signal(0.0_f32);
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .when(steady, |v| v.h(px(560.0)).max_h(relative(1.0)))
        .child(ui::modal_title("设置", move || session.close()))
        .child(ui::segments(
            "设置分类",
            [
                (Tab::Devices, "设备"),
                (Tab::Sound, "声音"),
                (Tab::Talk, "说话"),
                (Tab::Cues, "提示"),
                (Tab::Account, "账号"),
                (Tab::Version, "版本"),
            ],
            move || session.tab.get(),
            move |tab| {
                if !steady {
                    motion::glide();
                }
                session.tab.set(tab);
            },
        ))
        .child(dynamic(move || {
            let content = match session.tab.get() {
                Tab::Devices => devices(session),
                Tab::Sound => sound(session),
                Tab::Talk => talk(session),
                Tab::Cues => cues(session),
                Tab::Account => account::account(session),
                Tab::Version => version::version(session),
            };
            let content = content.when(steady, |v| v.min_h(move || px(room.get())));
            let scroll = ui::modal_scroll(content, steady)
                .on_layout(move |frame: &Bounds<Points>| room.set(frame.size.height.0));
            motion::rise(scroll, 4.0, motion::BASE)
        }))
        .into_element()
}

pub(crate) fn microphone(session: Session) -> impl IntoElement {
    ui::device_select(
        Icon::Mic,
        "麦克风",
        move || session.snapshot(|s| s.audio.devices.inputs.clone()),
        move || session.preferences(|p| p.input.clone()),
        move || session.snapshot(|s| s.audio.input.clone()),
        move |device| session.prefer(|p| p.input = device),
    )
}

pub(crate) fn speaker(session: Session) -> impl IntoElement {
    ui::device_select(
        Icon::Speaker,
        "扬声器",
        move || session.snapshot(|s| s.audio.devices.outputs.clone()),
        move || session.preferences(|p| p.output.clone()),
        move || session.snapshot(|s| s.audio.output.clone()),
        move |device| session.prefer(|p| p.output = device),
    )
}

pub(crate) fn chime_button(session: Session) -> impl IntoElement {
    ui::content_button(
        Variant::Secondary,
        [
            ui::icon(Icon::Speaking, 24.0).into_element(),
            text("播放测试声音").into_element(),
        ],
        move || session.play_chime(),
    )
}

fn devices(session: Session) -> View {
    view()
        .child(microphone(session))
        .child((!is_desktop()).then(|| {
            ui::hint("蓝牙耳机用自带麦克风时，声音会变差。选“手机麦克风”可以保持听歌的音质。")
        }))
        .child(ui::slider(
            Icon::Mic,
            "麦克风音量",
            PERCENT,
            "%",
            move || session.preferences(|p| p.input_volume),
            move |volume| session.prefer(|p| p.input_volume = volume),
        ))
        .child(ui::meter(move || session.meter().level, None))
        .child(speaker(session))
        .child(ui::slider(
            Icon::Speaking,
            "总音量",
            PERCENT,
            "%",
            move || session.preferences(|p| p.output_volume),
            move |volume| session.prefer(|p| p.output_volume = volume),
        ))
        .child(chime_button(session))
        .child((!is_desktop()).then(background_calls))
        .child(is_desktop().then(|| {
            ui::switch(
                Icon::Background,
                "关闭后留在托盘",
                "关掉窗口也不断线，从托盘图标打开或退出",
                move || session.preferences(|p| p.tray),
                move |on| session.prefer(|p| p.tray = on),
            )
        }))
        .child(when(
            move || is_desktop() && session.preferences(|p| p.tray),
            move || {
                ui::switch(
                    Icon::MiniWindow,
                    "悬浮窗",
                    "窗口关掉后，在桌面上显示房间里谁在说话",
                    move || session.preferences(|p| p.mini_window),
                    move |on| session.prefer(|p| p.mini_window = on),
                )
            },
        ))
}

/// Shows while the phone may cut off a call to save power.
fn background_calls() -> impl IntoElement {
    let unrestricted = signal(platform::unrestricted());
    // The answer is given outside the app.
    set_interval(Duration::from_secs(1), move || {
        let now = platform::unrestricted();
        if unrestricted.get_untracked() != now {
            unrestricted.set(now);
        }
    });
    when(
        move || !unrestricted.get(),
        || {
            view()
                .child(ui::list_action(
                    Icon::Background,
                    Variant::Secondary,
                    "允许后台不断线",
                    platform::ask_unrestricted,
                ))
                .child(ui::hint("系统的省电策略可能会在锁屏后中断通话。"))
        },
    )
}

fn noise(session: Session) -> View {
    let chosen = move || session.preferences(|p| p.noise_suppression.then_some(p.denoise));
    // One line each on a phone, as for the echo.
    let hint = move || match chosen() {
        None => "背景声会原样发出去。",
        Some(Denoise::Steady) => "只去掉风扇这类持续的声音，最省电。",
        Some(Denoise::Light) => "键盘、鼠标等杂音也会减轻，适合平时用。",
        Some(Denoise::Deep) => "去得最干净，更耗电，延迟略高。",
    };
    view()
        .gap_1p5()
        .child(ui::label(Icon::Noise, "降噪"))
        .child(ui::segments(
            "降噪",
            [
                (None, "关闭"),
                (Some(Denoise::Steady), "标准"),
                (Some(Denoise::Light), "智能"),
                (Some(Denoise::Deep), "强力"),
            ],
            chosen,
            move |choice| {
                session.prefer(|p| {
                    p.noise_suppression = choice.is_some();
                    p.denoise = choice.unwrap_or(p.denoise);
                });
            },
        ))
        .child(ui::hint(hint))
}

/// Whoever plays decides it for everyone.
fn share_quality(session: Session) -> View {
    let chosen = move || session.preferences(|p| p.share_quality);
    let hint = move || match chosen() {
        ShareQuality::Saving => "64 kbps，网速慢时用。",
        ShareQuality::High => "128 kbps，适合大多数音乐。",
        ShareQuality::Best => "192 kbps，几乎和原声一样。",
    };
    view()
        .gap_1p5()
        .child(ui::label(Icon::Listen, "一起听音质"))
        .child(ui::segments(
            "一起听音质",
            [
                (ShareQuality::Saving, "省流量"),
                (ShareQuality::High, "高"),
                (ShareQuality::Best, "极高"),
            ],
            chosen,
            move |quality| session.prefer(|p| p.share_quality = quality),
        ))
        .child(ui::hint(hint))
}

fn sound(session: Session) -> View {
    // One line each on a phone: what is below must not move with the choice.
    let quality_hint = move || {
        if session.preferences(|p| p.music) {
            "立体声，适合音乐，流量约为 4 倍。"
        } else {
            "单声道，省流量，适合聊天。"
        }
    };
    let echo_hint = move || {
        let supported = session.snapshot(|s| s.audio.system_aec);
        match session.preferences(|p| p.echo) {
            Echo::System if supported == Some(false) => "设备没有自带的，由 Callio 处理。",
            Echo::System => "用设备自带的回声消除，延迟最低。",
            Echo::Software => "由 Callio 处理，系统效果不好时用。",
            Echo::Off => "戴耳机时才关，否则别人会听到回声。",
        }
    };
    view()
        .child(
            view()
                .gap_1p5()
                .child(ui::label(Icon::Quality, "音质"))
                .child(ui::segments(
                    "音质",
                    [(false, "语音"), (true, "高音质")],
                    move || session.preferences(|p| p.music),
                    move |music| {
                        session.prefer(|p| {
                            p.music = music;
                            // It takes music for noise.
                            p.noise_suppression = !music;
                            // Instruments may be shrill.
                            p.soften = !music;
                        });
                    },
                ))
                .child(ui::hint(quality_hint)),
        )
        .child(when(
            move || session.can_play(),
            move || share_quality(session),
        ))
        .child(
            view()
                .gap_1p5()
                .child(ui::label(Icon::Echo, "回声消除"))
                .child(ui::segments(
                    "回声消除",
                    [
                        (Echo::System, "系统"),
                        (Echo::Software, "软件"),
                        (Echo::Off, "关闭"),
                    ],
                    move || session.preferences(|p| p.echo),
                    move |echo| session.prefer(|p| p.echo = echo),
                ))
                .child(ui::hint(echo_hint)),
        )
        .child(noise(session))
        .child(ui::switch(
            Icon::AutomaticGain,
            "自动调节音量",
            "离麦克风远近不同，音量也差不多",
            move || session.preferences(|p| p.automatic_gain),
            move |on| session.prefer(|p| p.automatic_gain = on),
        ))
        .child(ui::switch(
            Icon::Soften,
            "柔化刺耳声",
            "尖锐的声音会被压低，平时说话不变",
            move || session.preferences(|p| p.soften),
            move |on| session.prefer(|p| p.soften = on),
        ))
        .child(ui::switch(
            Icon::Limiter,
            "防爆音",
            "突然很大的声音会被压低",
            move || session.preferences(|p| p.limiter),
            move |on| session.prefer(|p| p.limiter = on),
        ))
}

/// What tells the user that something happened, besides the screen.
fn cues(session: Session) -> View {
    view()
        .child(ui::switch(
            Icon::Sounds,
            "操作提示音",
            "进出房间、开关麦克风和声音、断线时",
            move || session.preferences(|p| p.own_sounds),
            move |on| session.prefer(|p| p.own_sounds = on),
        ))
        .child(ui::switch(
            Icon::Members,
            "成员进出提示音",
            "有人进入或离开你所在的房间时",
            move || session.preferences(|p| p.member_sounds),
            move |on| session.prefer(|p| p.member_sounds = on),
        ))
        .child(ui::switch(
            Icon::MicOff,
            "静音时说话提醒",
            "忘记打开麦克风时，弹出提示并响一声",
            move || session.preferences(|p| p.mute_reminder),
            move |on| session.prefer(|p| p.mute_reminder = on),
        ))
        .child(ui::hint("打开提示音时会试听一次，音量跟随总音量。"))
        .child(ui::slider(
            Icon::Effects,
            "音效音量",
            (0, 100, 5),
            "%",
            move || session.preferences(|p| p.effect_volume),
            move |volume| session.prefer(|p| p.effect_volume = volume),
        ))
        // A desktop has nothing to feel it with.
        .child((!is_desktop()).then(|| {
            ui::switch(
                Icon::Haptics,
                "震动反馈",
                "按下按钮、切换选项、进出房间和出错时",
                move || session.preferences(|p| p.haptics),
                move |on| session.prefer(|p| p.haptics = on),
            )
        }))
}

fn talk(session: Session) -> View {
    let mut modes = vec![(TalkMode::Voice, "说话时")];
    if HAS_TALK_KEYS {
        modes.push((TalkMode::Push, "按键说话"));
    }
    modes.push((TalkMode::Always, "一直开启"));
    let mode = computed(move || session.preferences(|p| p.talk));
    view()
        .child(
            view()
                .gap_1p5()
                .child(ui::label(Icon::Mic, "什么时候发送声音"))
                .child(ui::segments(
                    "什么时候发送声音",
                    modes,
                    move || mode.get(),
                    move |mode| {
                        if is_desktop() {
                            motion::glide();
                        }
                        session.prefer(|p| p.talk = mode);
                    },
                )),
        )
        .child(dynamic(move || {
            let content = view().gap_4();
            let content = match mode.get() {
                TalkMode::Voice => {
                    let threshold = computed(move || session.preferences(|p| p.threshold()));
                    content
                        .child(ui::slider(
                            Icon::AutomaticGain,
                            "灵敏度",
                            (0, 100, 5),
                            "%",
                            move || session.preferences(|p| p.sensitivity),
                            move |value| session.prefer(|p| p.sensitivity = value),
                        ))
                        .child(ui::meter(move || session.meter().speech, Some(threshold)))
                        .child(ui::hint("绿条超过白线时，别人才听得到你。"))
                }
                TalkMode::Push => content
                    .child(ui::select_field(
                        Icon::Key,
                        "按键",
                        || {
                            let keys = TalkKey::ALL.map(TalkKey::name);
                            keys.map(|name| (name.to_owned(), name.to_owned())).into()
                        },
                        move || session.preferences(|p| p.key.name().to_owned()),
                        move || session.preferences(|p| p.key.name().to_owned()),
                        move |name| {
                            let key = TalkKey::ALL.into_iter().find(|key| key.name() == name);
                            if let Some(key) = key {
                                session.prefer(|p| p.key = key);
                            }
                        },
                    ))
                    .child(ui::hint("按住时别人听得到你，在其他窗口里也有效。")),
                TalkMode::Always => content.child(ui::hint("麦克风的声音会一直发送，背景声也会。")),
            };
            motion::rise(content, 4.0, motion::BASE)
        }))
}
