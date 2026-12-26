//! Plays music to the room, or sets how loud it is.

use std::time::Duration;

use callio_client::Source;
use nsh_core::prelude::*;

use super::dialogs::framed;
use crate::{
    session::{Playable, Playables, Session, plays_all_at_once},
    ui::{self, Icon, Variant, motion},
};

/// How often it looks which programs play something.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);
const COLUMNS: u16 = 3;
const ICON: f32 = 36.0;

/// Who plays, as the dialog shows it.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Nobody,
    Me,
    Other(String),
}

pub(super) fn listen(session: Session) -> AnyElement {
    let now = move || match session.who_plays() {
        None => Shown::Nobody,
        Some(_) if session.plays_to_room() => Shown::Me,
        Some(title) => Shown::Other(title),
    };
    let shown = signal(untracked(now));
    effect(move || {
        let now = now();
        // It keeps its content while it closes.
        if session.dialog_open() {
            shown.set(now);
        }
    });
    let shown = computed(move || shown.get());
    dynamic(move || match shown.get() {
        Shown::Nobody => choose(session, false),
        Shown::Me if plays_all_at_once() => framed(
            ui::modal_title("你正在播放", move || session.close()),
            shared_volume(session),
            Some(stop(session).into_element()),
        ),
        Shown::Me => choose(session, true),
        Shown::Other(title) => hear(session, title),
    })
    .into_element()
}

/// Where the sound comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum From {
    Programs,
    Outputs,
}

/// What to play. While the user `plays`, a press on something else changes to it at once.
fn choose(session: Session, plays: bool) -> AnyElement {
    let found = signal(None::<Playables>);
    let look = move || {
        if session.window_hidden.get_untracked() {
            return;
        }
        spawn(async move {
            let mut now = session.playables().await;
            let current = untracked(|| session.source());
            found.with_untracked(|known| {
                if let Some(known) = known {
                    keep_order(&mut now.programs, &known.programs);
                    keep_order(&mut now.outputs, &known.outputs);
                } else {
                    let is_other = |option: &Playable| Some(&option.source) != current.as_ref();
                    now.programs.sort_by_key(is_other);
                    now.outputs.sort_by_key(is_other);
                }
            });
            if found.with_untracked(|known| known.as_ref() != Some(&now)) {
                found.set(Some(now));
            }
        });
    };
    look();
    set_interval(LOOK_INTERVAL, look);

    let from = signal(match untracked(|| session.source()) {
        Some(Source::Output(_)) => From::Outputs,
        _ => From::Programs,
    });
    let options = computed(move || {
        found.with(|found| {
            let found = found.as_ref()?;
            Some(match from.get() {
                From::Programs => found.programs.clone(),
                From::Outputs => found.outputs.clone(),
            })
        })
    });
    let play = move |source: &Source| {
        let playable = options.with_untracked(|options| {
            let mut options = options.iter().flatten();
            options.find(|option| option.source == *source).cloned()
        });
        if let Some(playable) = playable {
            session.play(playable);
        }
    };
    let picked = signal(None::<Source>);
    // What is heard is most likely meant. Nothing else is chosen for the user, so that
    // nobody shares something by accident.
    let chosen = computed(move || {
        if plays {
            return session.source();
        }
        options.with(|options| {
            let options = options.as_deref().unwrap_or_default();
            picked.with(|picked| to_start(options, picked.as_ref()))
        })
    });
    let board = move || {
        view()
            .role(AccessibilityRole::Radiogroup)
            .label("播放哪里的声音")
            .grid()
            .grid_cols(COLUMNS)
            .gap_1()
            .children([each(
                move || options.get().unwrap_or_default(),
                |option: &Playable| option.source.clone(),
                move |option, _| {
                    choice(option, chosen, move |source| {
                        if !plays {
                            picked.set(Some(source));
                        } else if untracked(|| session.source()).as_ref() != Some(&source) {
                            play(&source);
                        }
                    })
                },
            )])
    };
    let nothing = move || {
        when(
            move || options.with(|options| options.as_ref().is_some_and(Vec::is_empty)),
            || {
                view()
                    .py_8()
                    .items_center()
                    .child(ui::hint("先打开要播放的程序"))
            },
        )
    };
    let bottom = if plays {
        view()
            .gap_4()
            .child(shared_volume(session))
            .child(stop(session))
    } else {
        let start = ui::button(Variant::Primary, "开始", move || {
            if let Some(source) = chosen.get_untracked() {
                play(&source);
                session.close();
            }
        });
        view().child(start.disabled(move || chosen.with(Option::is_none)))
    };
    let title = if plays {
        "你正在播放"
    } else {
        "一起听"
    };
    // Only the board scrolls, however much there is to choose from.
    view()
        .gap_4()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .child(ui::modal_title(title, move || session.close()))
        .child(ui::segments(
            "播放哪里的声音",
            [(From::Programs, "程序"), (From::Outputs, "输出设备")],
            move || from.get(),
            move |value| {
                motion::glide();
                from.set(value);
            },
        ))
        // Another tab starts at its top.
        .child(dynamic(move || {
            from.get();
            ui::tray(motion::rise(
                view().child(board()).child(nothing()),
                4.0,
                motion::BASE,
            ))
        }))
        .child(bottom)
        .into_element()
}

/// What the start button plays: what the user picked, or else what is heard. Nothing takes
/// the place of a pick that is gone, or the user would share what they did not choose.
fn to_start(options: &[Playable], picked: Option<&Source>) -> Option<Source> {
    let mut options = options.iter();
    let option = match picked {
        Some(picked) => options.find(|option| option.source == *picked),
        None => options.find(|option| option.sounds),
    };
    option.map(|option| option.source.clone())
}

/// What starts or stops to sound stays where it is, so that nothing moves under the
/// pointer.
fn keep_order(now: &mut [Playable], known: &[Playable]) {
    now.sort_by_key(|option| {
        let mut known = known.iter();
        let place = known.position(|before| before.source == option.source);
        place.unwrap_or(usize::MAX)
    });
}

fn choice(
    option: ReadSignal<Playable>,
    chosen: Memo<Option<Source>>,
    on_choose: impl Fn(Source) + 'static,
) -> impl IntoElement {
    let Playable {
        source, name, icon, ..
    } = option.get_untracked();
    let drawing = match icon {
        Some(icon) => image(icon)
            .size(px(ICON))
            .accessibility_elements_hidden(true)
            .into_element(),
        None => {
            let shape = match source {
                Source::Program(_) => Icon::Listen,
                Source::Output(_) if is_worn(&name) => Icon::Hear,
                Source::Output(_) | Source::Everything => Icon::Speaker,
            };
            ui::icon(shape, ICON).into_element()
        }
    };
    let sounds = move || option.with(|option| option.sounds);
    let is_chosen = computed({
        let source = source.clone();
        move || chosen.with(|chosen| chosen.as_ref() == Some(&source))
    });
    ui::tray_option(
        drawing,
        name,
        sounds,
        move || is_chosen.get(),
        move || on_choose(source.clone()),
    )
}

/// Whether an output is worn on the head, as far as its name tells.
fn is_worn(name: &str) -> bool {
    let name = name.to_lowercase();
    ["耳机", "耳麦", "headphone", "headset", "earphone"]
        .iter()
        .any(|word| name.contains(word))
}

/// How loud the user hears what someone else plays, and the end of it for managers.
fn hear(session: Session, title: String) -> AnyElement {
    let volume = ui::slider(
        Icon::Speaker,
        "音量",
        (0, 100, 5),
        "%",
        move || session.preferences(|p| p.listen_volume),
        move |volume| session.prefer(|p| p.listen_volume = volume),
    );
    framed(
        ui::modal_title(title, move || session.close()),
        view().child(volume),
        Some(when(move || session.role().manages(), move || stop(session)).into_element()),
    )
}

/// How loud the others get it.
fn shared_volume(session: Session) -> View {
    view().child(ui::slider(
        Icon::Speaker,
        "发给大家的音量",
        (0, 100, 5),
        "%",
        move || session.preferences(|p| p.share_volume),
        move |volume| session.prefer(|p| p.share_volume = volume),
    ))
}

fn stop(session: Session) -> impl IntoElement {
    ui::button(Variant::Danger, "停止播放", move || {
        session.stop_playing()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_takes_the_place_of_a_pick_that_is_gone() {
        let options = [(1, false), (2, true)].map(|(id, sounds)| Playable {
            source: Source::Program(id),
            name: String::new(),
            icon: None,
            sounds,
        });
        assert_eq!(to_start(&options, None), Some(Source::Program(2)));
        let picked = Source::Program(1);
        assert_eq!(to_start(&options, Some(&picked)), Some(picked.clone()));
        assert_eq!(to_start(&options[1..], Some(&picked)), None);
    }

    #[test]
    fn options_stay_where_they_were() {
        let option = |id| Playable {
            source: Source::Program(id),
            name: id.to_string(),
            icon: None,
            sounds: false,
        };
        let mut now = [4, 3, 1].map(option);
        keep_order(&mut now, &[1, 2, 3].map(option));
        assert_eq!(now, [1, 3, 4].map(option));
    }
}
