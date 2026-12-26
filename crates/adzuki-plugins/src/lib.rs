//! Runs WASM plugins (docs/extensions.md) with `wasmtime`, in a sandbox that gives them nothing: no files, network,
//! clock or random numbers, and a limit on memory and on steps, so that a ledger always loads the same.

mod convert;

use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use adzuki_core::data::Directive;
use adzuki_engine::ops::wasm::{self, Change, Host, Outcome};
use adzuki_syntax::options::Options;
use wasmtime::component::{Component, Linker, types::ComponentItem};
use wasmtime::{Config, Engine, Module, Store, StoreLimits, StoreLimitsBuilder, Trap};

/// What the interface gives.
mod bind {
    wasmtime::component::bindgen!({ path: "wit", world: "plugin" });
}
use bind::PluginPre;
use bind::adzuki::plugin::types as wit;

const MEMORY: usize = 512 << 20;
const STEPS: u64 = 5_000_000_000;
/// The largest plugin file: compiling is not counted in steps.
const FILE: usize = 32 << 20;
/// What a plugin may give back, in memory here.
const ANSWER: usize = 512 << 20;
/// Compiled plugins kept, for a program that loads its ledger again and again.
const KEPT: usize = 8;

/// Every load of this process runs WASM plugins from here on.
pub fn register() {
    wasm::register(&Sandbox);
}

struct Sandbox;

static ENGINE: LazyLock<Result<Engine, String>> = LazyLock::new(|| {
    let mut c = Config::new();
    c.consume_fuel(true);
    // the same numbers on every machine
    c.cranelift_nan_canonicalization(true);
    c.wasm_relaxed_simd(false);
    Engine::new(&c).map_err(|e| e.to_string())
});

type Compiled = (Arc<[u8]>, PluginPre<StoreLimits>);

static COMPILED: Mutex<VecDeque<Compiled>> = Mutex::new(VecDeque::new());

fn compiled(engine: &Engine, bytes: &[u8]) -> Result<PluginPre<StoreLimits>, String> {
    let kept = || COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, p)) = kept().iter().find(|(b, _)| **b == *bytes) {
        return Ok(p.clone());
    }
    let new = compile(engine, bytes)?;
    let mut all = kept();
    all.push_front((bytes.into(), new.clone()));
    all.truncate(KEPT);
    Ok(new)
}

fn compile(engine: &Engine, bytes: &[u8]) -> Result<PluginPre<StoreLimits>, String> {
    if bytes.len() > FILE {
        return Err(format!("it is over {} MB", FILE >> 20));
    }
    // a component is a file of another layer than a module: the fields after the magic number
    let wrapped;
    let component = match bytes.get(..8) {
        Some(b"\0asm\x01\0\0\0") => {
            Module::validate(engine, bytes).map_err(|e| format!("it can't be read: {e:#}"))?;
            // its reader trusts the sections that tell of the interface, and may panic on a broken one
            wrapped = std::panic::catch_unwind(|| {
                wit_component::ComponentEncoder::default()
                    .module(bytes)
                    .and_then(|e| e.validate(true).encode())
            })
            .map_err(|_| "what it says of its interface is broken".to_owned())?
            .map_err(|e| {
                asked(engine, bytes).unwrap_or(format!("it can't be made a component: {e:#}"))
            })?;
            &wrapped
        }
        Some(m) if m.starts_with(b"\0asm") => bytes,
        _ => return Err("it is not a WASM file".into()),
    };
    let component =
        Component::new(engine, component).map_err(|e| format!("it can't be read: {e:#}"))?;
    let asks: Vec<String> = component
        .component_type()
        .imports(engine)
        .filter(|(name, item)| {
            !(name.starts_with("adzuki:plugin/types@") && only_types(engine, &item.ty))
        })
        .map(|(name, _)| name.to_owned())
        .collect();
    if !asks.is_empty() {
        return Err(asks_for(&asks));
    }
    let linker = Linker::new(engine);
    linker
        .instantiate_pre(&component)
        .and_then(PluginPre::new)
        .map_err(|e| format!("it doesn't have the plugin interface: {e:#}"))
}

fn asks_for(names: &[String]) -> String {
    format!(
        "it asks for {}, and plugins are given nothing",
        names.join(", ")
    )
}

/// What a module that can't be a plugin asks for, when it was made for WASI or another host.
fn asked(engine: &Engine, bytes: &[u8]) -> Option<String> {
    let mut names: Vec<String> = Module::new(engine, bytes)
        .ok()?
        .imports()
        .filter(|i| i.module().starts_with("wasi") || i.module() == "env")
        .map(|i| format!("{} {}", i.module(), i.name()))
        .collect();
    names.truncate(5);
    (!names.is_empty()).then(|| asks_for(&names))
}

fn only_types(engine: &Engine, item: &ComponentItem) -> bool {
    matches!(item, ComponentItem::ComponentInstance(i)
        if i.exports(engine).all(|(_, e)| matches!(e.ty, ComponentItem::Type(_))))
}

impl Host for Sandbox {
    fn run(
        &self,
        _: &str,
        bytes: &[u8],
        entries: &[Arc<Directive>],
        options: &Options,
        config: Option<&str>,
    ) -> Result<Outcome, String> {
        let engine = ENGINE.as_ref().map_err(Clone::clone)?;
        let plugin = compiled(engine, bytes)?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY)
            .memories(1)
            .table_elements(1 << 20)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(engine, limits);
        store.limiter(|l| l);
        store.set_hostcall_fuel(ANSWER);
        store.set_fuel(STEPS).map_err(|e| e.to_string())?;
        let given = entries
            .iter()
            .map(|d| convert::entry(d))
            .collect::<Vec<_>>();
        let done = plugin
            .instantiate(&mut store)
            .and_then(|p| p.call_run(&mut store, &given, &convert::options(options), config));
        let outcome = match done {
            Ok(r) => r.map_err(|why| convert::plain(&why))?,
            Err(e) => {
                return Err(match e.downcast_ref::<Trap>() {
                    Some(Trap::OutOfFuel) => {
                        format!(
                            "it was stopped after {} billion steps",
                            STEPS / 1_000_000_000
                        )
                    }
                    Some(t) => format!("it stopped: {t}"),
                    None => format!("it stopped: {}", e.root_cause()),
                });
            }
        };
        changes(outcome, entries, &given)
    }
}

/// The plugin's answer, checked whole.
fn changes(
    outcome: wit::Outcome,
    entries: &[Arc<Directive>],
    given: &[wit::Entry],
) -> Result<Outcome, String> {
    let mut out = Outcome::default();
    let mut reader = convert::Reader::default();
    let mut touched = vec![false; entries.len()];
    let mut place = |n: u32| {
        let i = n as usize;
        match touched.get_mut(i) {
            None => Err(format!(
                "it changed entry {n}, and there are {}",
                entries.len()
            )),
            Some(true) => Err(format!("it changed entry {n} twice")),
            Some(t) => {
                *t = true;
                Ok(i)
            }
        }
    };
    for c in outcome.changes {
        out.changes.push(match c {
            wit::Change::Add(e) => Change::Add(
                reader
                    .entry(e, None)
                    .map_err(|why| format!("an entry it added: {why}"))?,
            ),
            wit::Change::Replace((n, e)) => {
                let i = place(n)?;
                let new = reader
                    .entry(e, Some((&entries[i], &given[i])))
                    .map_err(|why| format!("entry {n} as it changed it: {why}"))?;
                Change::Replace(i, new)
            }
            wit::Change::Remove(n) => Change::Remove(place(n)?),
        });
    }
    for p in outcome.problems {
        if let Some(n) = p.entry.filter(|&n| n as usize >= entries.len()) {
            return Err(format!(
                "it reported entry {n}, and there are {}",
                entries.len()
            ));
        }
        out.problems
            .push((p.entry.map(|n| n as usize), convert::plain(&p.message)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn why(bytes: &[u8]) -> String {
        Sandbox
            .run("/p.wasm", bytes, &[], &Options::default(), None)
            .expect_err("it can't run")
    }

    // what plugins do is checked with real ones: oracle/plugins_diff.py
    #[test]
    fn what_is_no_plugin_says_so() {
        assert_eq!(why(b""), "it is not a WASM file");
        assert_eq!(why(b"some text"), "it is not a WASM file");
        // a module, and a component, with nothing in them
        let module = why(b"\0asm\x01\0\0\0");
        assert!(module.contains("plugin interface"), "{module}");
        let component = why(b"\0asm\x0d\0\x01\0");
        assert!(component.contains("plugin interface"), "{component}");
        // cut short
        let cut = why(b"\0asm\x0d\0\x01\0\x07");
        assert!(cut.contains("can't be read"), "{cut}");
    }
}
