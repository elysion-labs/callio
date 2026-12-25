//! Devices, sound, when to talk, and the account.

use callio_client::AecKind;
use nsh_core::prelude::*;

use super::account;
use crate::{
    platform::{HAS_TALK_KEYS, TalkKey},
    preferences::{Echo, TalkMode},
    session::{Session, Tab},
    ui::{self, Icon, Variant, motion},
};

const PERCENT: (u8, u8, u8) = (0, 200, 5);

pub(crate) fn settings(session: Session) -> AnyElement {
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        // The tabs do not move the dialog's edges.
        .h(px(560.0))
        .max_h(relative(1.0))
        .child(ui::modal_title("设置", move || session.close()))
        .child(ui::segments(
            "设置分类",
            [
                (Tab::Devices, "设备"),
                (Tab::Sound, "声音"),
                (Tab::Talk, "说话"),
                (Tab::Cues, "提示音"),
                (Tab::Account, "账号"),
            ],
            move || session.tab.get(),
            move |tab| session.tab.set(tab),
        ))
        .child(dynamic(move || {
            let content = match session.tab.get() {
                Tab::Devices => devices(session),
                Tab::Sound => sound(session),
                Tab::Talk => talk(session),
                Tab::Cues => cues(session),
                Tab::Account => account::account(session),
            };
            // Room for the light around keys, which the scroll would cut off.
            let content = content.gap_4().px_1().py_1();
            scroll()
                .flex_1()
                .mx(px(-4.0))
                .child(motion::rise(content, 4.0, motion::BASE))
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
        // A phone's microphone follows its output.
        .child(is_desktop().then(|| microphone(session)))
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
        .child((!is_desktop()).then(|| ui::hint("手机的麦克风会跟随扬声器或耳机。")))
        .child(ui::slider(
            Icon::Speaking,
            "总音量",
            PERCENT,
            "%",
            move || session.preferences(|p| p.output_volume),
            move |volume| session.prefer(|p| p.output_volume = volume),
        ))
        .child(chime_button(session))
}

fn sound(session: Session) -> View {
    let quality_hint = move || {
        if session.preferences(|p| p.music) {
            "立体声，适合音乐，流量约为语音的 4 倍。建议戴耳机并关闭降噪。"
        } else {
            "单声道，省流量，适合聊天。"
        }
    };
    let echo_hint = move || {
        let kind = session.snapshot(|s| s.audio.aec);
        match session.preferences(|p| p.echo) {
            Echo::System if kind == Some(AecKind::Software) => {
                "这个设备没有自带的回声消除，正在由 Callio 处理。"
            }
            Echo::System => "用设备自带的回声消除，延迟最低。",
            Echo::Software => "由 Callio 处理，系统效果不好时用。",
            Echo::Off => "只在戴耳机时关闭，否则别人会听到自己的声音。",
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
                        });
                    },
                ))
                .child(ui::hint(quality_hint)),
        )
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
        .child(ui::switch(
            Icon::Noise,
            "降噪",
            "去掉风扇、键盘等背景声",
            move || session.preferences(|p| p.noise_suppression),
            move |on| session.prefer(|p| p.noise_suppression = on),
        ))
        .child(ui::switch(
            Icon::AutomaticGain,
            "自动调节音量",
            "离麦克风远近不同，音量也差不多",
            move || session.preferences(|p| p.automatic_gain),
            move |on| session.prefer(|p| p.automatic_gain = on),
        ))
        .child(ui::switch(
            Icon::Limiter,
            "防爆音",
            "突然很大的声音会被压低",
            move || session.preferences(|p| p.limiter),
            move |on| session.prefer(|p| p.limiter = on),
        ))
}

/// The short sounds for what happens.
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
        .child(ui::hint("打开时会试听一次，音量跟随总音量。"))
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
                    move |mode| session.prefer(|p| p.talk = mode),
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
