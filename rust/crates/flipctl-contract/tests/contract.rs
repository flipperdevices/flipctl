use flipctl_contract::*;

#[test]
fn built_in_profiles_parse() {
    let all = profiles::all();
    assert_eq!(all.len(), 6);
    assert!(all.iter().any(|p| p.id == "flipper-one" && p.screen.width == 256.0 && p.frame.keys.len() == 5));
}

#[test]
fn a_short_yaml_manifest_parses() {
    let m = AppManifest::parse(
        r#"
apiVersion: flipctl.dev/v1
kind: App
metadata: {id: demo.hello, title: Hello}
spec:
  commands:
    scan: {exec: sim/wifi-scan}
  screens:
    main:
      title: Hello
      softkeys:
        run: {label: Scan, action: {run: scan}}
      body:
        type: stack
        children:
          - {type: text, text: "Hi {{form.name}}", size: large}
          - {type: input, id: name, label: Name, value: you}
          - type: list
            items: {bind: job.records, sort: rssi, desc: true, label: "{{ssid}}", detail: "{{rssi}} dBm"}
          - {type: gauge, label: RSSI, value: {bind: job.last, field: rssi}, min: -100, max: -30}
          - {type: button, label: Back, action: back}
"#,
    )
    .unwrap();
    let Node::Stack(s) = &m.spec.screens["main"].body else { panic!() };
    assert_eq!(s.children.len(), 5);
    assert!(matches!(&s.children[2], Node::List(List { items: Data::Bind(b), .. }) if b.sort.as_deref() == Some("rssi")));
}

#[test]
fn errors_name_what_to_fix() {
    let base = "apiVersion: flipctl.dev/v1\nkind: App\nmetadata: {id: demo.x, title: X}\nspec:\n  screens:\n    main:\n      body: {type: button, label: Go, action: {run: scan}}\n";
    let e = AppManifest::parse(base).unwrap_err().to_string();
    assert!(e.contains("run unknown command \"scan\""), "{e}");
    let e = AppManifest::parse(&base.replace("button", "buton")).unwrap_err().to_string();
    assert!(e.contains("buton"), "{e}");
    let e = AppManifest::parse(&base.replace("label: Go", "label: Go, colour: red")).unwrap_err().to_string();
    assert!(e.contains("colour"), "{e}");
}
