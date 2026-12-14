//! Audio effects made easy: one call adds a tuned audio effect to a clip, for people and for
//! agents.
//!
//! The catalogue (`filmcraft_project::effect_defs`) and the generic commands
//! (`effects.apply`, `effects.setParam`, `effects.remove`) stay the source of truth; these
//! commands are the short recipes on top: `audioFx.list` says what there is, and `audioFx.add`,
//! `audioFx.eq`, `audioFx.reverb`, `audioFx.gate` and `audioFx.compress` add one effect with its
//! settings in a single call and a single undo step. Every value is checked before the edit, so a
//! bad one leaves the project untouched.

use filmcraft_project::{ClipId, EffectDef, EffectInstance, EffectKind, ParamKind, ParamValue, effect_defs, find_effect};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, clips_p, has_seq, str_p};
use crate::{Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;

fn spec(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: has_seq, run, journal: true, named: crate::commands::NamedKeys::NONE }
}
fn query(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false, named: crate::commands::NamedKeys::NONE }
}

/// The Equalizer: the parametric one, so every band keeps its own frequency and Q.
const EQ: &str = "parametric_eq";
/// The reverb with the seven spaces an editor picks from (see `filmcraft_audio_dsp::effects::reverbs::IMPULSES`).
const REVERB: &str = "convolution_reverb";
/// The Compressor, Expander, Limiter and Auto Gate in one effect.
const DYNAMICS: &str = "dynamics_rack";

/// A three-band tone setting: the low shelf, the mid band and the high shelf.
struct Tone {
    name: &'static str,
    low: f64,
    mid: f64,
    high: f64,
    /// The high-pass filter it switches on, in Hz: `None` keeps it off.
    high_pass: Option<f64>,
}

/// The Equalizer presets. `flat` is the effect with every band at 0.
const TONES: [Tone; 6] = [
    Tone { name: "dialogue", low: -2.0, mid: 2.0, high: 1.5, high_pass: Some(80.0) },
    Tone { name: "podcast", low: -3.0, mid: 2.5, high: 2.0, high_pass: Some(90.0) },
    Tone { name: "music", low: 1.0, mid: 0.0, high: 1.0, high_pass: None },
    Tone { name: "warm", low: 3.0, mid: 0.0, high: -1.5, high_pass: None },
    Tone { name: "bright", low: -1.0, mid: 1.0, high: 3.0, high_pass: None },
    Tone { name: "flat", low: 0.0, mid: 0.0, high: 0.0, high_pass: None },
];

/// The reverb spaces, in the order the impulse list has them.
const SPACES: [(&str, &str); 7] = [
    ("small-room", "Small Room"),
    ("medium-room", "Medium Room"),
    ("large-hall", "Large Hall"),
    ("cathedral", "Cathedral"),
    ("plate", "Plate"),
    ("ambience", "Ambience"),
    ("vocal-booth", "Vocal Booth"),
];

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        query("audioFx.list", "List Audio Effects", r#"{"category":str? (a folder under Audio Effects, e.g. "Filter and EQ")}"#, list),
        spec(
            "audioFx.add",
            "Add Audio Effect",
            r#"{"clip":id?,"effect":"parametric_eq|Parametric Equalizer|…","preset":str?,"params":{str:num|str|bool}?}"#,
            add,
        ),
        spec(
            "audioFx.eq",
            "Add Equalizer",
            r#"{"clip":id?,"preset":"dialogue|podcast|music|warm|bright|flat"?,"low":dB?,"mid":dB?,"high":dB?,"freqLow":Hz?,"freqMid":Hz?,"freqHigh":Hz?}"#,
            eq,
        ),
        spec(
            "audioFx.reverb",
            "Add Reverb",
            r#"{"clip":id?,"space":"small-room|medium-room|large-hall|cathedral|plate|ambience|vocal-booth"?,"mix":%?,"predelay":ms?,"width":%?,"gain":dB?}"#,
            reverb,
        ),
        spec("audioFx.gate", "Add Noise Gate", r#"{"clip":id?,"threshold":dB?,"attack":ms?,"release":ms?,"hold":ms?}"#, gate),
        spec("audioFx.compress", "Add Compressor", r#"{"clip":id?,"threshold":dB?,"ratio":n?,"attack":ms?,"release":ms?,"makeup":dB?}"#, compress),
    ]
}

/// The clip an audio effect goes on: `clip` when given, else the selection, retargeted to a linked
/// audio clip when the selection is a picture (as `effects.apply` does).
fn clip_for(s: &Session, p: &Value, cmd: &str) -> Result<ClipId> {
    let clips = clips_p(s, p);
    if clips.is_empty() {
        return Err(bad(cmd, "select a clip first, or pass `clip`"));
    }
    crate::commands::audio_effect_targets(s, &clips)
        .first()
        .copied()
        .ok_or_else(|| bad(cmd, "audio effects need an audio clip (or a video clip with linked audio)"))
}

/// The catalogue entry `name` names by id or by label.
fn definition(name: &str, cmd: &str) -> Result<&'static EffectDef> {
    let def = find_effect(name)
        .or_else(|| effect_defs().iter().find(|def| def.name.eq_ignore_ascii_case(name)))
        .ok_or_else(|| bad(cmd, format!("unknown effect `{name}`; audioFx.list has the ids")))?;
    if def.kind != EffectKind::Audio {
        return Err(bad(cmd, format!("`{name}` is not an audio effect")));
    }
    Ok(def)
}

/// A JSON value as the parameter's own value, clamped to what the effect takes.
fn value_for(def: &EffectDef, id: &str, value: &Value, cmd: &str) -> Result<ParamValue> {
    let d = def.param(id).ok_or_else(|| bad(cmd, format!("`{}` has no parameter `{id}`", def.id)))?;
    match &d.kind {
        ParamKind::Float { min, max, .. } => {
            let n = value.as_f64().ok_or_else(|| bad(cmd, format!("`{id}` takes a number")))?;
            if !n.is_finite() {
                return Err(bad(cmd, format!("`{id}` must be a finite number")));
            }
            Ok(ParamValue::Float(n.clamp(*min, *max)))
        }
        ParamKind::Bool => value.as_bool().map(ParamValue::Bool).ok_or_else(|| bad(cmd, format!("`{id}` takes true or false"))),
        ParamKind::Choice(options) => match value {
            Value::String(name) => options
                .iter()
                .position(|option| option.eq_ignore_ascii_case(name))
                .map(|index| ParamValue::Choice(index as u32))
                .ok_or_else(|| bad(cmd, format!("`{id}` takes one of {}", options.join(", ")))),
            Value::Number(n) => n
                .as_u64()
                .filter(|index| (*index as usize) < options.len())
                .map(|index| ParamValue::Choice(index as u32))
                .ok_or_else(|| bad(cmd, format!("`{id}` takes one of {}", options.join(", ")))),
            _ => Err(bad(cmd, format!("`{id}` takes one of {}", options.join(", ")))),
        },
        ParamKind::Text => value.as_str().map(|text| ParamValue::Text(text.to_owned())).ok_or_else(|| bad(cmd, format!("`{id}` takes text"))),
        _ => Err(bad(cmd, format!("`{id}` cannot be set from one value"))),
    }
}

/// Adds `def` to `clip` with `values`, as one undo step, and answers where it landed.
fn add_with(s: &mut Session, cmd: &str, clip: ClipId, def: &'static EffectDef, values: Vec<(&'static str, ParamValue)>) -> Result<usize> {
    let label = format!("Add {}", def.name);
    let index = s
        .edit_sequence(&label, move |q, _, _| {
            let (_, it) = q.find_item_mut(clip).ok_or(filmcraft_edit::EditError::NoItem(clip))?;
            let mut inst: EffectInstance = def.instance();
            // `values` were checked against `def` before the edit, so every id is one of its parameters
            for (id, value) in values {
                if let Some(param) = inst.params.get_mut(id) {
                    param.value = value;
                }
            }
            it.effects.push(inst);
            Ok(it.effects.len() - 1)
        })
        .map_err(|error| bad(cmd, error.to_string()))?;
    Ok(index)
}

/// Reads `params` into the values `def` takes, checking every one before the edit.
fn params_for(def: &'static EffectDef, p: &Value, cmd: &str) -> Result<Vec<(&'static str, ParamValue)>> {
    let Some(map) = p.get("params") else { return Ok(Vec::new()) };
    let map = map.as_object().ok_or_else(|| bad(cmd, "`params` must be an object of parameter ids"))?;
    let mut values = Vec::new();
    for (id, value) in map {
        let value = value_for(def, id, value, cmd)?;
        let id = def.param(id).ok_or_else(|| bad(cmd, format!("`{}` has no parameter `{id}`", def.id)))?.id;
        values.push((id, value));
    }
    Ok(values)
}

fn list(_s: &mut Session, p: &Value) -> Result<Value> {
    let category = str_p(p, "category").map(|c| c.to_ascii_lowercase());
    let out: Vec<Value> = effect_defs()
        .iter()
        .filter(|def| def.kind == EffectKind::Audio)
        .filter(|def| category.as_ref().is_none_or(|c| def.category.join("/").to_ascii_lowercase().contains(c)))
        .map(|def| {
            let mut v = json!({
                "id": def.id,
                "name": def.name,
                "category": def.category,
                "params": def.params.iter().map(param_json).collect::<Vec<_>>(),
            });
            let presets: &[&str] = match def.id {
                EQ => &["dialogue", "podcast", "music", "warm", "bright", "flat"],
                REVERB => &["small-room", "medium-room", "large-hall", "cathedral", "plate", "ambience", "vocal-booth"],
                _ => &[],
            };
            if !presets.is_empty() {
                v["presets"] = json!(presets);
            }
            v
        })
        .collect();
    Ok(Value::Array(out))
}

fn param_json(p: &filmcraft_project::ParamDef) -> Value {
    let mut v = json!({
        "id": p.id,
        "label": p.label,
        "default": serde_json::to_value(&p.default).unwrap_or_default(),
        "animatable": p.animatable,
    });
    match &p.kind {
        ParamKind::Float { min, max, unit, .. } => {
            v["type"] = json!("float");
            v["min"] = json!(min);
            v["max"] = json!(max);
            v["unit"] = json!(unit);
        }
        ParamKind::Choice(options) => {
            v["type"] = json!("choice");
            v["options"] = json!(options);
        }
        ParamKind::Bool => v["type"] = json!("bool"),
        ParamKind::Text => v["type"] = json!("text"),
        ParamKind::Point => v["type"] = json!("point"),
        ParamKind::Color => v["type"] = json!("color"),
        ParamKind::Angle => v["type"] = json!("angle"),
        ParamKind::Curve { .. } => v["type"] = json!("curve"),
        ParamKind::Wheel => v["type"] = json!("wheel"),
        ParamKind::Path => v["type"] = json!("path"),
    }
    v
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "audioFx.add";
    let name = str_p(p, "effect").ok_or_else(|| bad(cmd, "need `effect`"))?;
    let def = definition(name, cmd)?;
    let clip = clip_for(s, p, cmd)?;
    let mut values = match str_p(p, "preset") {
        Some(preset) => preset_values(def, preset, cmd)?,
        None => Vec::new(),
    };
    values.extend(params_for(def, p, cmd)?);
    let index = add_with(s, cmd, clip, def, values)?;
    Ok(json!({"clip": clip.0, "index": index, "effect": def.id}))
}

/// A named setting of `def`: the Equalizer's tones and the reverb's spaces.
fn preset_values(def: &'static EffectDef, preset: &str, cmd: &str) -> Result<Vec<(&'static str, ParamValue)>> {
    if def.id == EQ {
        let tone = TONES.iter().find(|t| t.name.eq_ignore_ascii_case(preset)).ok_or_else(|| {
            let names: Vec<&str> = TONES.iter().map(|t| t.name).collect();
            bad(cmd, format!("unknown preset `{preset}`; the Equalizer has {}", names.join(", ")))
        })?;
        let mut values =
            vec![("low_gain", ParamValue::Float(tone.low)), ("mid_gain", ParamValue::Float(tone.mid)), ("high_gain", ParamValue::Float(tone.high))];
        if let Some(hz) = tone.high_pass {
            values.push(("hp_on", ParamValue::Bool(true)));
            values.push(("hp_freq", ParamValue::Float(hz)));
        }
        return Ok(values);
    }
    if def.id == REVERB {
        let space = space(preset).ok_or_else(|| {
            let names: Vec<&str> = SPACES.iter().map(|(name, _)| *name).collect();
            bad(cmd, format!("unknown space `{preset}`; the reverb has {}", names.join(", ")))
        })?;
        return Ok(vec![("impulse", ParamValue::Choice(space))]);
    }
    Err(bad(cmd, format!("`{}` has no presets", def.id)))
}

/// The index of the reverb space named `name` (`large-hall`, or `Large Hall`).
fn space(name: &str) -> Option<u32> {
    SPACES.iter().position(|(id, label)| id.eq_ignore_ascii_case(name) || label.eq_ignore_ascii_case(name)).map(|index| index as u32)
}

/// `key` as a number, when the request has it.
fn number(p: &Value, key: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite number"))),
        Some(_) => Err(bad(cmd, format!("`{key}` must be a number"))),
    }
}

fn eq(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "audioFx.eq";
    let def = definition(EQ, cmd)?;
    let clip = clip_for(s, p, cmd)?;
    let mut values = match str_p(p, "preset") {
        Some(preset) => preset_values(def, preset, cmd)?,
        None => Vec::new(),
    };
    // An explicit value wins over the preset.
    for (key, id) in
        [("low", "low_gain"), ("mid", "mid_gain"), ("high", "high_gain"), ("freqLow", "low_freq"), ("freqMid", "mid_freq"), ("freqHigh", "high_freq")]
    {
        if let Some(n) = number(p, key, cmd)? {
            let value = value_for(def, id, &json!(n), cmd)?;
            values.retain(|(held, _)| *held != id);
            values.push((id, value));
        }
    }
    if values.is_empty() {
        return Err(bad(cmd, "give a `preset`, or `low` / `mid` / `high` in dB"));
    }
    let index = add_with(s, cmd, clip, def, values)?;
    Ok(json!({"clip": clip.0, "index": index, "effect": def.id}))
}

fn reverb(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "audioFx.reverb";
    let def = definition(REVERB, cmd)?;
    let clip = clip_for(s, p, cmd)?;
    let name = str_p(p, "space").unwrap_or("large-hall");
    let impulse = space(name).ok_or_else(|| {
        let names: Vec<&str> = SPACES.iter().map(|(id, _)| *id).collect();
        bad(cmd, format!("unknown space `{name}`; the reverb has {}", names.join(", ")))
    })?;
    let mut values = vec![("impulse", ParamValue::Choice(impulse))];
    for (key, id) in [("mix", "mix"), ("predelay", "predelay"), ("width", "width"), ("gain", "gain")] {
        if let Some(n) = number(p, key, cmd)? {
            values.push((id, value_for(def, id, &json!(n), cmd)?));
        }
    }
    let index = add_with(s, cmd, clip, def, values)?;
    Ok(json!({"clip": clip.0, "index": index, "effect": def.id, "space": SPACES[impulse as usize].0}))
}

fn gate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "audioFx.gate";
    let def = definition(DYNAMICS, cmd)?;
    let clip = clip_for(s, p, cmd)?;
    let mut values = vec![("gate_on", ParamValue::Bool(true))];
    for (key, id) in [("threshold", "gate_threshold"), ("attack", "gate_attack"), ("release", "gate_release"), ("hold", "gate_hold")] {
        if let Some(n) = number(p, key, cmd)? {
            values.push((id, value_for(def, id, &json!(n), cmd)?));
        }
    }
    let index = add_with(s, cmd, clip, def, values)?;
    Ok(json!({"clip": clip.0, "index": index, "effect": def.id}))
}

fn compress(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "audioFx.compress";
    let def = definition(DYNAMICS, cmd)?;
    let clip = clip_for(s, p, cmd)?;
    let mut values = vec![("comp_on", ParamValue::Bool(true))];
    for (key, id) in
        [("threshold", "comp_threshold"), ("ratio", "comp_ratio"), ("attack", "comp_attack"), ("release", "comp_release"), ("makeup", "comp_makeup")]
    {
        if let Some(n) = number(p, key, cmd)? {
            values.push((id, value_for(def, id, &json!(n), cmd)?));
        }
    }
    let index = add_with(s, cmd, clip, def, values)?;
    Ok(json!({"clip": clip.0, "index": index, "effect": def.id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn demo() -> Session {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s
    }

    fn a1_clip(s: &Session) -> u64 {
        s.active_sequence().unwrap().audio_tracks[0].items[0].id.0
    }

    /// The stored value of the last effect on the demo's first audio clip.
    fn last_param(s: &Session, clip: u64, param: &str) -> ParamValue {
        let it = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap().1.clone();
        it.effects.last().unwrap().params.get(param).unwrap().value.clone()
    }

    #[test]
    fn list_names_every_audio_effect_with_its_parameters_and_presets() {
        let mut s = demo();
        let list = s.execute("audioFx.list", json!({})).unwrap();
        let arr = list.as_array().unwrap();
        let eq = arr.iter().find(|e| e["id"] == EQ).expect("the Equalizer is listed");
        assert!(eq["params"].as_array().unwrap().iter().any(|p| p["id"] == "low_gain"));
        assert!(eq["presets"].as_array().unwrap().iter().any(|p| p == "dialogue"));
        let reverb = arr.iter().find(|e| e["id"] == REVERB).expect("the reverb is listed");
        assert_eq!(reverb["presets"].as_array().unwrap().len(), SPACES.len());
        assert!(arr.iter().any(|e| e["id"] == DYNAMICS));
        // the audio effects, and no video one
        let ids: Vec<&str> = arr.iter().filter_map(|e| e["id"].as_str()).collect();
        assert!(ids.contains(&EQ) && ids.contains(&REVERB), "{ids:?}");
        assert!(!ids.contains(&"gaussian_blur"), "video effects stay out");
        let folder = s.execute("audioFx.list", json!({"category": "Filter and EQ"})).unwrap();
        let folder = folder.as_array().unwrap();
        assert!(folder.iter().any(|e| e["id"] == EQ));
        assert!(folder.iter().all(|e| e["category"][1] == "Filter and EQ"));
    }

    #[test]
    fn add_sets_the_parameters_in_the_same_call() {
        let mut s = demo();
        let clip = a1_clip(&s);
        s.execute("audioFx.add", json!({"clip": clip, "effect": EQ, "params": {"low_gain": 6.0, "hp_on": true}})).unwrap();
        assert_eq!(last_param(&s, clip, "low_gain"), ParamValue::Float(6.0));
        assert_eq!(last_param(&s, clip, "hp_on"), ParamValue::Bool(true));
    }

    #[test]
    fn a_bad_effect_or_value_changes_nothing() {
        let mut s = demo();
        let clip = a1_clip(&s);
        let before = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap().1.effects.len();
        let err = s.execute("audioFx.add", json!({"clip": clip, "effect": "no_such_effect"})).unwrap_err().to_string();
        assert!(err.contains("audioFx.list"), "the error says where the ids are: {err}");
        let err = s.execute("audioFx.add", json!({"clip": clip, "effect": EQ, "params": {"not_a_band": 1.0}})).unwrap_err().to_string();
        assert!(err.contains("not_a_band"), "{err}");
        let after = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap().1.effects.len();
        assert_eq!(after, before, "a refused add leaves no effect");
    }

    #[test]
    fn eq_presets_set_three_bands_and_the_high_pass() {
        let mut s = demo();
        let clip = a1_clip(&s);
        s.execute("audioFx.eq", json!({"clip": clip, "preset": "dialogue"})).unwrap();
        let dialogue = TONES.iter().find(|t| t.name == "dialogue").unwrap();
        assert_eq!(last_param(&s, clip, "mid_gain"), ParamValue::Float(dialogue.mid));
        assert_eq!(last_param(&s, clip, "hp_on"), ParamValue::Bool(true));
        // an explicit band wins over the preset's
        s.execute("audioFx.eq", json!({"clip": clip, "preset": "warm", "high": 4.0})).unwrap();
        assert_eq!(last_param(&s, clip, "high_gain"), ParamValue::Float(4.0));
    }

    #[test]
    fn every_reverb_space_resolves_to_its_impulse() {
        let mut s = demo();
        let clip = a1_clip(&s);
        for (index, (id, _)) in SPACES.iter().enumerate() {
            let answer = s.execute("audioFx.reverb", json!({"clip": clip, "space": id, "mix": 45.0})).unwrap();
            assert_eq!(answer["space"], *id);
            assert_eq!(last_param(&s, clip, "impulse"), ParamValue::Choice(index as u32), "{id}");
            assert_eq!(last_param(&s, clip, "mix"), ParamValue::Float(45.0), "{id}");
            s.execute("effects.remove", json!({"clip": clip, "index": answer["index"]})).unwrap();
        }
        let err = s.execute("audioFx.reverb", json!({"clip": clip, "space": "cave"})).unwrap_err().to_string();
        assert!(err.contains("large-hall"), "the error lists the spaces: {err}");
    }

    #[test]
    fn gate_and_compressor_set_their_own_switches() {
        let mut s = demo();
        let clip = a1_clip(&s);
        s.execute("audioFx.gate", json!({"clip": clip, "threshold": -42.0})).unwrap();
        assert_eq!(last_param(&s, clip, "gate_on"), ParamValue::Bool(true));
        assert_eq!(last_param(&s, clip, "gate_threshold"), ParamValue::Float(-42.0));
        s.execute("audioFx.compress", json!({"clip": clip, "ratio": 4.0, "threshold": -24.0})).unwrap();
        assert_eq!(last_param(&s, clip, "comp_on"), ParamValue::Bool(true));
        assert_eq!(last_param(&s, clip, "comp_ratio"), ParamValue::Float(4.0));
        assert_eq!(last_param(&s, clip, "comp_threshold"), ParamValue::Float(-24.0));
    }
}
