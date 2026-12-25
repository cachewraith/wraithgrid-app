//! One plugin's WebAssembly, run by `wasmi` (ADR 0007, sections 1 and 6). The guest gets one
//! import, `wraithgrid_v1.call`, and no WASI. `call` *pauses* the guest: the host answers while
//! no guest code is on the stack, puts the answer in the guest's memory through `wg_alloc` (a
//! metered call of its own) and lets it go on. A `call` made inside `wg_alloc` is an error, so a
//! plugin can't nest calls until the app's own stack ends.

use std::fmt;
use std::time::{Duration, Instant};

use wasmi::errors::{ErrorKind, FuelError, HostError};
use wasmi::{
    Caller, Config, EnforcedLimits, Engine, Error, ExternType, Func, Linker, Memory, Module,
    ResumableCall, Store, StoreLimits, StoreLimitsBuilder, TrapCode, Val, ValType,
};

pub const MODULE_MAX: usize = 4 * 1024 * 1024;
pub const MEMORY_MAX: usize = 64 * 1024 * 1024;
/// One request or reply; the broker keeps most of them smaller.
pub const MESSAGE_MAX: usize = 1024 * 1024 + 64 * 1024;
/// The import module of API 1. A breaking change is a new one beside it.
pub const IMPORT: &str = "wraithgrid_v1";
const TABLE_MAX: usize = 10_000;
/// Fuel between two looks at the clock: well under a millisecond of work.
const SLICE: u64 = 200_000;
/// The most one instruction may ask for at once (a large memory fill), else it is stopped.
const STEP_MAX: u64 = 50_000_000;

/// Why a call into a plugin ended without an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// It ran past its time.
    TooLong,
    /// The app is stopping it.
    Asked,
    /// It crashed or broke the interface's rules, in words for its log.
    Crashed(String),
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stopped::TooLong => f.write_str("it ran for too long"),
            Stopped::Asked => f.write_str("it was stopped"),
            Stopped::Crashed(why) => f.write_str(why),
        }
    }
}

fn crashed<T>(why: impl Into<String>) -> Result<T, Stopped> {
    Err(Stopped::Crashed(why.into()))
}

/// The guest called `call`: what it points at. Never seen outside this file.
#[derive(Debug)]
struct Asks {
    ptr: u32,
    len: u32,
}

impl fmt::Display for Asks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a request made where none is allowed")
    }
}

impl HostError for Asks {}

/// How long a call may work, and who can end it. Waiting for the network is not work.
pub struct Clock<'a> {
    pub started: Instant,
    pub most: Duration,
    /// Time spent waiting, taken off.
    pub waited: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

impl<'a> Clock<'a> {
    pub fn new(most: Duration, stop: &'a dyn Fn() -> bool) -> Self {
        Clock {
            started: Instant::now(),
            most,
            waited: Duration::ZERO,
            stop,
        }
    }

    pub fn worked(&self) -> Duration {
        self.started.elapsed().saturating_sub(self.waited)
    }

    fn check(&self) -> Result<(), Stopped> {
        if (self.stop)() {
            Err(Stopped::Asked)
        } else if self.worked() > self.most {
            Err(Stopped::TooLong)
        } else {
            Ok(())
        }
    }
}

/// Answers one request: the reply's bytes, and how long it waited for something outside.
pub type Answer<'a> = &'a mut dyn FnMut(&[u8]) -> (Vec<u8>, Duration);

fn engine() -> Engine {
    let mut c = Config::default();
    c.consume_fuel(true)
        .allow_start_fn(false)
        .wasm_multi_memory(false)
        .wasm_custom_page_sizes(false)
        .wasm_wide_arithmetic(false)
        .ignore_custom_sections(true)
        .set_max_recursion_depth(1000)
        .set_max_cached_stacks(1)
        .enforced_limits(EnforcedLimits::strict());
    Engine::new(&c)
}

/// A module that was read and checked, not running.
pub struct Checked {
    module: Module,
}

impl Checked {
    /// Reads a module and refuses one that asks for anything but `call`. Slow for a large one:
    /// never on the UI thread.
    pub fn new(wasm: &[u8]) -> Result<Checked, String> {
        if wasm.len() > MODULE_MAX {
            return Err("plugin.wasm is larger than 4 MB.".into());
        }
        if !wasm.starts_with(b"\0asm") {
            return Err("plugin.wasm is not a WebAssembly file.".into());
        }
        let module = Module::new(&engine(), wasm)
            .map_err(|e| format!("plugin.wasm can't be used: {}", first_line(&e)))?;
        for i in module.imports() {
            if i.module() != IMPORT || i.name() != "call" {
                return Err(format!(
                    "plugin.wasm asks for {}.{}, which Wraithgrid doesn't give to plugins.",
                    short(i.module()),
                    short(i.name())
                ));
            }
            let right = matches!(i.ty(), ExternType::Func(f)
                if f.params() == [ValType::I32, ValType::I32] && f.results() == [ValType::I64]);
            if !right {
                return Err("plugin.wasm has another form of wraithgrid_v1.call.".into());
            }
        }
        let func = |name: &str, params: &[ValType], results: &[ValType]| match module
            .get_export(name)
        {
            Some(ExternType::Func(f)) if f.params() == params && f.results() == results => Ok(()),
            _ => Err(format!("plugin.wasm has no {name} function.")),
        };
        func("wg_alloc", &[ValType::I32], &[ValType::I32])?;
        func("wg_handle", &[ValType::I32, ValType::I32], &[ValType::I64])?;
        if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
            return Err("plugin.wasm doesn't export its memory.".into());
        }
        Ok(Checked { module })
    }

    /// Starts it: a memory of its own, nothing shared with other plugins.
    pub fn start(&self) -> Result<Instance, Stopped> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY_MAX)
            .table_elements(TABLE_MAX)
            .instances(1)
            .memories(1)
            .tables(1)
            .build();
        let engine = self.module.engine();
        let mut store = Store::new(engine, limits);
        store.limiter(|l| l);
        let mut linker = <Linker<StoreLimits>>::new(engine);
        linker
            .func_wrap(
                IMPORT,
                "call",
                |_: Caller<'_, StoreLimits>, ptr: u32, len: u32| -> Result<i64, Error> {
                    Err(Error::host(Asks { ptr, len }))
                },
            )
            .map_err(|e| Stopped::Crashed(short(&e.to_string())))?;
        store
            .set_fuel(STEP_MAX)
            .map_err(|e| Stopped::Crashed(first_line(&e)))?;
        let instance = linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|e| Stopped::Crashed(format!("it didn't start: {}", first_line(&e))))?;
        let func = |store: &Store<StoreLimits>, name: &str| {
            instance
                .get_func(store, name)
                .ok_or_else(|| Stopped::Crashed(format!("it has no {name}")))
        };
        let (alloc, handle) = (func(&store, "wg_alloc")?, func(&store, "wg_handle")?);
        let Some(memory) = instance.get_memory(&store, "memory") else {
            return crashed("it has no memory");
        };
        Ok(Instance {
            store,
            alloc,
            handle,
            memory,
        })
    }
}

/// A running plugin. After an error it is thrown away: its memory may be half written.
pub struct Instance {
    store: Store<StoreLimits>,
    alloc: Func,
    handle: Func,
    memory: Memory,
}

/// What one stretch of guest code came to.
enum Step {
    Done(Val),
    Asks(wasmi::ResumableCallHostTrap, Asks),
}

impl Instance {
    /// Gives the plugin one message and returns its answer; its requests go to `answer`.
    pub fn handle(
        &mut self,
        message: &[u8],
        clock: &mut Clock<'_>,
        answer: Answer<'_>,
    ) -> Result<Vec<u8>, Stopped> {
        let (ptr, len) = self.put(message, clock)?;
        let args = [Val::I32(ptr as i32), Val::I32(len as i32)];
        let mut step = self.run(self.handle, &args, Val::I64(0), clock)?;
        loop {
            match step {
                Step::Done(v) => return self.take(v.i64().unwrap_or(0) as u64),
                Step::Asks(paused, a) => {
                    let request = self.read(a.ptr, a.len)?;
                    let (reply, waited) = answer(&request);
                    clock.waited += waited;
                    clock.check()?;
                    let (ptr, len) = self.put(&reply, clock)?;
                    let packed = Val::I64(((u64::from(ptr) << 32) | u64::from(len)) as i64);
                    self.fuel(SLICE)?;
                    let mut out = [Val::I64(0)];
                    let next = paused.resume(&mut self.store, &[packed], &mut out);
                    step = self.follow(next, out, clock)?;
                }
            }
        }
    }

    fn fuel(&mut self, n: u64) -> Result<(), Stopped> {
        self.store
            .set_fuel(n)
            .map_err(|e| Stopped::Crashed(first_line(&e)))
    }

    fn run(
        &mut self,
        f: Func,
        args: &[Val],
        empty: Val,
        clock: &Clock<'_>,
    ) -> Result<Step, Stopped> {
        clock.check()?;
        self.fuel(SLICE)?;
        let mut out = [empty];
        let call = f.call_resumable(&mut self.store, args, &mut out);
        self.follow(call, out, clock)
    }

    /// Goes on, a slice of fuel at a time, until the guest is done or asks for something.
    fn follow(
        &mut self,
        mut call: Result<ResumableCall, Error>,
        mut out: [Val; 1],
        clock: &Clock<'_>,
    ) -> Result<Step, Stopped> {
        loop {
            match call {
                Ok(ResumableCall::Finished) => return Ok(Step::Done(out[0].clone())),
                Ok(ResumableCall::HostTrap(t)) => {
                    let Some(a) = t.host_error().downcast_ref::<Asks>() else {
                        return crashed(first_line(t.host_error()));
                    };
                    let a = Asks {
                        ptr: a.ptr,
                        len: a.len,
                    };
                    return Ok(Step::Asks(t, a));
                }
                Ok(ResumableCall::OutOfFuel(p)) => {
                    clock.check()?;
                    let need = p.required_fuel();
                    if need > STEP_MAX {
                        return crashed("it asked for too much work in one step");
                    }
                    self.fuel(need.max(SLICE))?;
                    call = p.resume(&mut self.store, &mut out);
                }
                Err(e) => return crashed(trap(&e)),
            }
        }
    }

    /// Puts bytes in the guest's memory, where its own `wg_alloc` made room.
    fn put(&mut self, bytes: &[u8], clock: &Clock<'_>) -> Result<(u32, u32), Stopped> {
        let Ok(len) = u32::try_from(bytes.len()) else {
            return crashed("a message is too long");
        };
        let ptr = match self.run(self.alloc, &[Val::I32(len as i32)], Val::I32(0), clock)? {
            Step::Done(v) => v.i32().unwrap_or(0) as u32,
            Step::Asks(..) => return crashed("it made a request inside wg_alloc"),
        };
        if ptr == 0 && len > 0 {
            return crashed("it has no room for a message");
        }
        self.memory
            .write(&mut self.store, ptr as usize, bytes)
            .map_err(|_| Stopped::Crashed("wg_alloc gave a place outside its memory".into()))?;
        Ok((ptr, len))
    }

    fn take(&self, packed: u64) -> Result<Vec<u8>, Stopped> {
        self.read((packed >> 32) as u32, packed as u32)
    }

    fn read(&self, ptr: u32, len: u32) -> Result<Vec<u8>, Stopped> {
        let (ptr, len) = (ptr as usize, len as usize);
        if len > MESSAGE_MAX {
            return crashed("a message is too long");
        }
        let all = self.memory.data(&self.store);
        match ptr.checked_add(len).and_then(|end| all.get(ptr..end)) {
            Some(b) => Ok(b.to_vec()),
            None => crashed("a message points outside its memory"),
        }
    }
}

fn trap(e: &Error) -> String {
    let limit = matches!(e.kind(), ErrorKind::Fuel(FuelError::OutOfFuel { .. }));
    match e.as_trap_code() {
        _ if limit => "it asked for too much work in one step".into(),
        Some(TrapCode::UnreachableCodeReached) => "it crashed (a panic)".into(),
        Some(TrapCode::StackOverflow) => "it crashed (calls nested too deep)".into(),
        Some(TrapCode::GrowthOperationLimited) => "it needs more than 64 MB of memory".into(),
        Some(_) | None => format!("it crashed ({})", first_line(e)),
    }
}

fn first_line(e: &Error) -> String {
    short(e.to_string().lines().next().unwrap_or("unknown error"))
}

/// Text from the module itself, cut and without anything that isn't plain.
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}
