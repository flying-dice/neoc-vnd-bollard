//! Unit tests of the arguments' own types: names, references, signals and options (`cargo test --lib
//! --no-default-features`, Luau embedded). From the legacy crate's own tests, unchanged in what they hold.

use neoc_module::mlua::{Lua, Value};
use neoc_module::mlua_ir::FromLuaArg;

use super::*;

fn read<T: FromLuaArg>(lua: &Lua, source: &str) -> Result<T, String> {
    let value: Value = lua.load(source).eval().unwrap();
    T::from_lua_arg(value, lua)
}

#[test]
fn a_name_is_dockers_alphabet_and_cannot_leave_its_path_segment() {
    for good in ["web", "web-1", "a.b_c", "0123abcdef", "A"] {
        assert_eq!(container_name(good), Ok(()), "{good:?}");
    }
    for bad in [
        "", "-web", ".", "..", "a/b", "a?b", "a b", "a%2fb", "a#b", "é",
    ] {
        assert!(container_name(bad).is_err(), "{bad:?} was accepted");
        assert!(
            volume_name(bad).is_err() && network_name(bad).is_err(),
            "{bad:?} was accepted"
        );
    }
    assert!(container_name(&"a".repeat(MAX_NAME + 1)).is_err());
}

#[test]
fn an_image_reference_keeps_its_registry_tag_and_digest() {
    for good in [
        "nginx",
        "nginx:1.27",
        "library/nginx",
        "registry:5000/team/app:1.2",
        "app@sha256:abc123",
    ] {
        assert_eq!(image_reference(good), Ok(()), "{good:?}");
    }
    for bad in [
        "", "/nginx", "nginx/", "a//b", "../etc", "a/./b", "a?b", "a b", "a%b",
    ] {
        assert!(image_reference(bad).is_err(), "{bad:?} was accepted");
    }
}

#[test]
fn a_pull_without_a_tag_names_latest_and_never_every_tag() {
    let target = |reference: &str| ImageRef(reference.to_owned()).pull_target();
    assert_eq!(target("nginx"), ("nginx".into(), Some("latest".into())));
    assert_eq!(target("nginx:1.27"), ("nginx".into(), Some("1.27".into())));
    assert_eq!(
        target("registry:5000/team/app"),
        ("registry:5000/team/app".into(), Some("latest".into()))
    );
    assert_eq!(
        target("registry:5000/team/app:1.2"),
        ("registry:5000/team/app".into(), Some("1.2".into()))
    );
    assert_eq!(target("app@sha256:abc"), ("app@sha256:abc".into(), None));
}

#[test]
fn options_refuse_unknown_keys_and_wrong_types() {
    let lua = Lua::new();
    let defaults = read::<Logs>(&lua, "nil").unwrap();
    assert!(defaults.stdout && defaults.stderr && !defaults.follow && defaults.tail.is_none());
    let unknown = read::<Logs>(&lua, "{ tial = 5 }").unwrap_err();
    assert!(unknown.contains("unknown field `tial`"), "{unknown}");
    assert!(read::<Logs>(&lua, "'all'").is_err());

    let logs = read::<Logs>(&lua, "{ follow = true, tail = 50, stderr = false }").unwrap();
    assert_eq!(
        (logs.follow, logs.tail, logs.stdout, logs.stderr),
        (true, Some(50), true, false)
    );
    for refused in [
        "{ follow = 1 }",
        "{ tail = 1.5 }",
        "{ tail = 1e12 }",
        "{ tail = -1 }",
    ] {
        assert!(
            read::<Logs>(&lua, refused).is_err(),
            "{refused} was accepted"
        );
    }

    let connect = read::<ConnectOptions>(&lua, "{ timeout = 2.5 }").unwrap();
    assert_eq!(connect.timeout, Some(2.5));
    assert!(read::<ConnectOptions>(&lua, "{ host = true }").is_err());
    // the three files of a TLS client come together
    let tls = read::<ConnectOptions>(
        &lua,
        "{ tls = { ca = 'ca.pem', cert = 'cert.pem', key = 'key.pem' } }",
    );
    assert_eq!(tls.unwrap().tls.unwrap().key, "key.pem");
    assert!(read::<ConnectOptions>(&lua, "{ tls = { ca = 'ca.pem' } }").is_err());
    assert!(read::<ConnectOptions>(&lua, "{ tls_ca = 'ca.pem' }").is_err());
}

#[test]
fn filters_are_lists_of_values_by_name() {
    let lua = Lua::new();
    let listed = read::<ListImages>(
        &lua,
        "{ filters = { dangling = { 'true' }, label = { 'a=1', 'b' } } }",
    )
    .unwrap();
    let filters = listed.filters.unwrap();
    assert_eq!(filters["dangling"], vec!["true"]);
    assert_eq!(filters["label"], vec!["a=1", "b"]);
    for refused in [
        "{ filters = { status = 1 } }",
        "{ filters = 'running' }",
        "{ filters = { status = 'running' } }",
        // a table of names is not a list of values: read as one it would be no filter at all
        "{ filters = { label = { ['app=web'] = true } } }",
    ] {
        assert!(
            read::<ListImages>(&lua, refused).is_err(),
            "{refused} was accepted"
        );
    }
    assert!(read::<ExecOptions>(&lua, "{ env = { A = '1' } }").is_err());
    assert!(read::<ExecOptions>(&lua, "{ env = {} }").is_ok());
}

#[test]
fn a_signal_is_a_name_or_a_number() {
    let lua = Lua::new();
    let kill = read::<Kill>(&lua, "{ signal = 'SIGHUP' }").unwrap();
    assert_eq!(kill.signal, Some(Signal("SIGHUP".to_owned())));
    let refused = read::<Kill>(&lua, "{ signal = 'HUP; rm' }").unwrap_err();
    assert!(
        refused.contains("a signal is its name or its number"),
        "{refused}"
    );
    assert!(read::<Kill>(&lua, "{ signal = '' }").is_err());
    assert!(read::<Stop>(&lua, "{ timeout = 5, signal = '9' }").is_ok());
}

#[test]
fn a_name_is_checked_as_an_argument_and_as_an_option() {
    let lua = Lua::new();
    assert_eq!(read::<ContainerName>(&lua, "'web-1'").unwrap().0, "web-1");
    let refused = read::<ContainerName>(&lua, "'a/b'").unwrap_err();
    assert!(
        refused.contains("the container must be a name or an id"),
        "{refused}"
    );
    assert!(read::<ContainerName>(&lua, "42").is_err());
    assert!(read::<ImageRef>(&lua, "'nginx?tag=x'").is_err());
    let named = read::<CreateContainer>(&lua, "{ name = 'web' }").unwrap();
    assert_eq!(named.name, Some(ContainerName("web".to_owned())));
    let refused = read::<CreateContainer>(&lua, "{ name = 'a/b' }").unwrap_err();
    assert!(
        refused.contains("the container must be a name or an id"),
        "{refused}"
    );
}
