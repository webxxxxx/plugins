    use super::*;

    #[test]
    fn mcp_tool_policy_blocks_reserved_and_honors_allow_deny() {
        let mut server = McpServer {
            id: "mcp-policy".to_string(),
            name: "demo".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string(), "list".to_string()],
            deny_tools: vec!["read_secret*".to_string()],
            top_level: false,
        };
        assert!(mcp_tool_allowed(&server, "read_file"));
        assert!(mcp_tool_allowed(&server, "list"));
        assert!(!mcp_tool_allowed(&server, "read_secret_key"));
        assert!(!mcp_tool_allowed(&server, "write_file"));
        assert!(!mcp_tool_allowed(&server, "agent.approve"));
        assert!(!mcp_tool_allowed(&server, "mcp.call"));
    }

    #[test]
    fn host_tool_filter_excludes_self_lifecycle_and_raw_forwarding() {
        for allowed in [
            "webxui.list_pages",
            "file.read",
            "svcd.services",
            "svcd.config_write",
            "svcd.auth_password",
            "svcd.bundle",
            "svcd.flow_defs",
            "svcd.flow_run_definition",
            "svcd.flow_targets",
            "svcd.flow_def_put",
            "svcd.flow_run_submit",
            "svcd.flow_def_arm",
            "svcd.flow_run_approve",
            "svcd.flow_runs_start",
        ] {
            assert!(host_tool_allowed(allowed), "{allowed} should be allowed");
        }
        for denied in [
            "agent.status",
            "agent.start",
            "webxui.start",
            "mcp.call", "mcp.tools", "mcp.servers",
            "svcd.start",
            "svcd.stop",
            "svcd.restart",
            "svcd.enable",
            "svcd.disable",
            "svcd.reload",
            "svcd.install",
            "svcd.uninstall",
            "svcd.restart_daemon",
            "svcd.shutdown",
            "svcd.upgrade",
        ] {
            assert!(!host_tool_allowed(denied), "{denied} should be denied");
        }
    }

    #[test]
    fn load_host_tool_catalog_filters_policy_and_maps_permissions_from_mock_host() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let bodies = [json!({
                "services": [
                    {"summary": {"id": "webxui", "enabled": true, "state": "running"}},
                    {"summary": {"id": "svcd", "enabled": true, "state": "running"}},
                    {"summary": {"id": "off", "enabled": false, "state": "stopped"}},
                    {"summary": {"id": "web-search", "enabled": true, "state": "stopped"}}
                ]
            }), json!({
                "version": 1,
                "tools": [
                    {
                        "name": "webxui.list_pages",
                        "description": "List webxui pages",
                        "plugin": "webxui",
                        "pluginName": "WebXUI 页面管理",
                        "tags": ["webxui", "pages"],
                        "inputSchema": {
                            "type": "object",
                            "properties": {"project": {"type": "string"}},
                            "required": ["project"],
                            "additionalProperties": false
                        },
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "svcd.config_write",
                        "description": "Write plugin config",
                        "plugin": "svcd",
                        "pluginName": "宿主管理",
                        "inputSchema": {
                            "properties": {"path": {"type": "string"}},
                            "required": ["path"],
                            "additionalProperties": false
                        },
                        "annotations": {"readOnlyHint": false}
                    },
                    {
                        "name": "file.read",
                        "description": "Read a file",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "web-search.search",
                        "description": "搜索 Web",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "web-fetch.fetch",
                        "description": "抓取网页",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "bad.schema",
                        "description": "",
                        "inputSchema": "not-a-schema"
                    },
                    {
                        "name": "a.b_c",
                        "description": "first",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "a_b.c",
                        "description": "second",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "agent.status",
                        "description": "self",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "webxui.start",
                        "description": "start",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "svcd.stop",
                        "description": "stop",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "mcp.call",
                        "description": "raw forwarding",
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "off.tool",
                        "description": "disabled plugin tool",
                        "plugin": "off",
                        "inputSchema": {"type": "object"}
                    }
                ]
            })];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                requests.push(read_request(&mut stream));
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
            requests
        });
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("proj-a")).expect("project a");
        std::fs::create_dir_all(temp.path().join("proj-b")).expect("project b");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            true,
            client,
        )
        .expect("host catalog");
        let requests = server.join().expect("mock host");
        assert_eq!(requests.len(), 2);
        assert!(
            requests[0].contains("\"name\":\"svcd.services\""),
            "{}",
            requests[0]
        );
        assert!(
            requests[1].contains("\"name\":\"svcd.capability_catalog\""),
            "{}",
            requests[1]
        );
        let names: Vec<&str> = catalog
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "webxui.list_pages",
                "svcd.config_write",
                "bad.schema",
                "a.b_c",
                "a_b.c"
            ]
        );
        let read = catalog.find("webxui.list_pages").expect("read entry");
        assert_eq!(read.display_name, "webxui_list_pages");
        assert_eq!(read.plugin, "webxui");
        assert_eq!(read.plugin_display, "WebXUI 页面管理");
        assert_eq!(read.permission, ToolPermission::ReadOnly);
        assert!(read.description.contains("[WebXUI 页面管理]"));
        assert!(read.description.contains("只读，自动放行"));
        assert!(read.description.contains("生命周期操作"));
        assert!(!read.description.contains("tools_search"));
        assert!(read.description.chars().count() <= 400);
        assert_eq!(read.input_schema["type"], "object");
        assert_eq!(read.input_schema["required"], json!(["project"]));
        assert_eq!(read.input_schema["additionalProperties"], false);
        assert_eq!(read.tags, vec!["webxui".to_string(), "pages".to_string()]);
        assert_eq!(
            catalog.find("webxui_list_pages").expect("readable lookup").name,
            "webxui.list_pages"
        );
        let write = catalog.find("svcd.config_write").expect("write entry");
        assert_eq!(write.permission, ToolPermission::Write);
        assert_eq!(write.plugin_display, "宿主管理");
        assert!(write.description.contains("写操作，按会话权限与审批策略处理"));
        assert_eq!(write.input_schema["type"], "object");
        assert_eq!(write.input_schema["required"], json!(["path"]));
        assert_eq!(write.input_schema["additionalProperties"], false);
        assert_eq!(
            write.tags,
            vec!["config".to_string(), "svcd".to_string(), "write".to_string()]
        );
        let bad = catalog.find("bad.schema").expect("degraded schema entry");
        assert!(bad.schema_degraded);
        assert_eq!(
            bad.input_schema,
            json!({"type": "object", "properties": {}})
        );
        assert!(bad.description.contains("bad 的 schema 能力"));
        assert!(bad.description.contains("已降级为空对象"));
        assert_eq!(
            catalog.find("a.b_c").expect("first collision").display_name,
            "a_b_c"
        );
        assert_eq!(
            catalog.find("a_b.c").expect("second collision").display_name,
            "a_b_c_2"
        );
        assert_ne!(
            catalog.find("a.b_c").expect("first collision").display_name,
            catalog.find("a_b.c").expect("second collision").display_name
        );
        assert!(catalog.find("file.read").is_none());
        assert!(catalog.find("web-search.search").is_none());
        assert!(catalog.find("web-fetch.fetch").is_none());
        assert_eq!(
            catalog
                .replacement_for("file.read")
                .expect("file replacement")
                .replaced_by,
            "read_file"
        );
        assert_eq!(
            catalog
                .replacement_for("web_search_search")
                .expect("readable replacement lookup")
                .name,
            "web-search.search"
        );
        assert!(catalog.find("agent.status").is_none());
        assert!(catalog.find("webxui.start").is_none());
        assert!(catalog.find("svcd.stop").is_none());
        assert!(catalog.find("mcp.call").is_none());
        assert!(catalog.applies_to(&temp.path().join("proj-a")));
        assert!(catalog.applies_to(&temp.path().join("proj-b")));
        assert!(catalog.applies_to(temp.path()));
        let project_c = temp.path().join("proj-c");
        std::fs::create_dir_all(&project_c).expect("project c created later");
        assert!(
            catalog.applies_to(&project_c),
            "host tool catalog covers projects created after core build"
        );
        let outside = tempfile::tempdir().expect("outside dir");
        assert!(!catalog.applies_to(outside.path()));
    }

    #[test]
    fn configured_host_catalog_applies_preset_and_project_filters() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project_a = temp.path().join("proj-a");
        let project_b = temp.path().join("proj-b");
        std::fs::create_dir_all(&project_a).expect("proj a");
        std::fs::create_dir_all(&project_b).expect("proj b");
        let catalog = HostToolCatalog::new(
            vec![
                ToolCatalogEntry::new(
                    "webxui.list_pages",
                    "webxui",
                    "列出页面",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::ReadOnly,
                    vec![],
                ),
                ToolCatalogEntry::new(
                    "svcd.config_write",
                    "svcd",
                    "写配置",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::Write,
                    vec![],
                ),
            ],
            temp.path(),
        );
        let config = Config {
            host_tool_projects: vec![crate::config::HostToolProjectAssignment {
                projects: vec!["PROJ-A".to_string()],
                all_projects: false,
                groups: vec!["webxui".to_string()],
                plugins: Vec::new(),
            }],
            ..Config::default()
        };
        let preset = Preset {
            tool_groups: Some(vec!["webxui".to_string()]),
            host_tools: Some(vec!["webxui.list_pages".to_string()]),
            ..standard_preset()
        };
        let catalog = configured_host_catalog(
            catalog,
            &config,
            &preset,
            vec!["webxui".to_string()],
            &[],
        );
        let read = catalog.find("webxui.list_pages").expect("read tool");
        let write = catalog.find("svcd.config_write").expect("write tool");
        assert!(catalog.entry_allowed(read, &project_a, false));
        assert!(!catalog.entry_allowed(write, &project_a, false));
        assert!(!catalog.entry_allowed(read, &project_b, false));
        assert!(!catalog.entry_allowed(read, temp.path(), false));
        assert!(catalog.entry_allowed(read, &project_a, true));
        let write_preset = Preset {
            tool_groups: None,
            host_tools: Some(Vec::new()),
            ..standard_preset()
        };
        let empty = configured_host_catalog(
            HostToolCatalog::new(
                vec![read.clone()],
                temp.path(),
            ),
            &Config::default(),
            &write_preset,
            Vec::new(),
            &[],
        );
        assert!(!empty.entry_allowed(read, &project_a, false));
    }

    #[test]
    fn preset_activate_rebuilds_core_with_tool_filters() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, _arguments| {
                assert_eq!(service, "svcd");
                counter.fetch_add(1, AtomicOrdering::SeqCst);
                match capability {
                    "capability_catalog" => Ok(json!({
                        "version": 1,
                        "tools": [{
                            "name": "svcd.services",
                            "description": "List services",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true},
                            "plugin": "svcd",
                            "pluginName": "宿主管理"
                        }]
                    })),
                    "services" => Ok(json!({
                        "services": [{"summary": {"id": "svcd", "displayName": "宿主管理"}}]
                    })),
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let config = Config {
            web_tools: false,
            host_tools: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new_with_host_client(
            config,
            temp.path(),
            None,
            client,
            false,
        )
        .expect("plugin");
        let initial_calls = calls.load(AtomicOrdering::SeqCst);
        assert!(initial_calls >= 1);
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Filtered",
                "description": "仅只读宿主工具",
                "tool_groups": ["host_read"],
                "host_tools": ["svcd.services"]
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let after = calls.load(AtomicOrdering::SeqCst);
        assert!(
            after >= initial_calls + 1,
            "activating the preset must rebuild core and reload the host catalog"
        );
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], preset_id);
    }

    #[test]
    fn deferred_host_tools_load_on_first_capability_call() {
        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(StdMutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, _arguments| {
                assert_eq!(service, "svcd");
                recorded
                    .lock()
                    .expect("counter lock poisoned")
                    .push(capability.to_string());
                match capability {
                    "capability_catalog" => Ok(json!({
                        "version": 1,
                        "tools": [{
                            "name": "svcd.services",
                            "description": "List services",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true},
                            "plugin": "svcd",
                            "pluginName": "宿主管理"
                        }]
                    })),
                    "services" => Ok(json!({
                        "services": [{"summary": {"id": "svcd", "displayName": "宿主管理"}}]
                    })),
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let mut plugin = AgentPlugin::new_with_host_client(
            Config::default(),
            temp.path(),
            None,
            client,
            true,
        )
        .expect("plugin");
        assert!(plugin.host_tools_pending.load(Ordering::Relaxed));
        assert!(calls.lock().expect("counter lock poisoned").is_empty());
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["ok"], true);
        assert!(!plugin.host_tools_pending.load(Ordering::Relaxed));
        assert_eq!(
            *calls.lock().expect("counter lock poisoned"),
            vec![
                "services".to_string(),
                "services".to_string(),
                "capability_catalog".to_string()
            ]
        );
        // TTL 内读取扩展列表复用缓存；手动刷新才会再次访问宿主目录。
        let before = calls.lock().expect("counter lock poisoned").len();
        let listed = call_json(&mut plugin, "extensions_list", &json!({}));
        assert_eq!(listed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before);
        let refreshed = call_json(&mut plugin, "extensions_refresh", &json!({}));
        assert_eq!(refreshed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before + 1);
    }

    #[test]
    fn host_web_tools_stay_in_catalog_when_native_web_tools_are_disabled() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let bodies = [json!({
                "services": [
                    {"summary": {"id": "web-search", "enabled": true, "state": "stopped"}},
                    {"summary": {"id": "web-fetch", "enabled": true, "state": "stopped"}}
                ]
            }), json!({
                "version": 1,
                "tools": [
                    {
                        "name": "web-search.search",
                        "description": "搜索 Web",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "web-fetch.fetch",
                        "description": "抓取网页",
                        "inputSchema": {"type": "object"},
                        "annotations": {"readOnlyHint": true}
                    }
                ]
            })];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let _ = read_request(&mut stream);
                let body = body.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        let temp = tempfile::tempdir().expect("tempdir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            false,
            client,
        )
        .expect("host catalog");
        server.join().expect("mock host");
        assert!(catalog.alternatives().is_empty());
        assert!(catalog.find("web-search.search").is_some());
        assert!(catalog.find("web-fetch.fetch").is_some());
    }

    #[test]
    fn load_host_tools_can_be_disabled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let temp = tempfile::tempdir().expect("tempdir");
        let client = Arc::new(SvcdPluginClient::new().with_base_url("http://127.0.0.1:9"));
        assert!(load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            false,
            true,
            client
        )
        .is_none());
    }

    #[test]
    fn mcp_allowed_workspaces_and_tool_names_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("workspace");
        std::fs::create_dir_all(root.join("proj-a").join(".scratch")).expect("proj a");
        std::fs::create_dir_all(root.join("proj-b").join(".scratch")).expect("proj b");
        let server = McpServer {
            id: "mcp-1".to_string(),
            name: "local".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string()],
            deny_tools: vec!["delete_*".to_string()],
            top_level: false,
        };
        let projects = vec![
            Project {
                name: "proj-a".to_string(),
                path: std::fs::canonicalize(root.join("proj-a")).expect("proj a path"),
            },
            Project {
                name: "proj-b".to_string(),
                path: std::fs::canonicalize(root.join("proj-b")).expect("proj b path"),
            },
        ];
        let allowed = mcp_allowed_workspaces(&root, &projects, &server);
        assert_eq!(allowed.len(), 1);
        assert!(allowed[0].ends_with("proj-a"));
        let mut all = server.clone();
        all.all_projects = true;
        all.projects.clear();
        let allowed_all = mcp_allowed_workspaces(&root, &projects, &all);
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-a")));
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-b")));
    }

    #[test]
    fn rebuilding_core_keeps_the_active_session_usable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        // mcp_save rebuilds the Core for new sessions while the active session
        // must stay alive on the old Core; no projects means no host MCP call.
        call_json(
            &mut plugin,
            "mcp_save",
            &json!({"name": "noop-mcp", "enabled": true, "projects": []}),
        );
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "after core rebuild"}),
        );
        let state = wait_idle(&mut plugin);
        assert_eq!(state["session_id"], session_id);
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_powershell_command_reuses_window() {
        let (_, args) = reveal_powershell_command(Path::new(
            r"D:\svcd\data\plugins\agent\data\workspace\default",
        ));
        let encoded = args.split_whitespace().last().expect("encoded");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64");
        let units: Vec<u16> = bytes
            .chunks(2)
            .filter(|chunk| chunk.len() == 2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let script = String::from_utf16_lossy(&units);
        assert!(script.contains("LocationURL"));
        assert!(script.contains("SvcdForeground"));
        assert!(script.contains("SetWindowPos"));
        assert!(script.contains("explorer.exe"));
    }

    #[test]
    fn reveal_display_path_strips_windows_verbatim_prefix() {
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\UNC\server\share\proj")),
            PathBuf::from(r"\\server\share\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
    }

    #[test]
    fn plugin_file_preview_download_and_guard() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["project"], "default");
        assert_eq!(state["reveal_supported"], reveal_supported());
        let workspace = temp.path().join("workspace").join("default");
        std::fs::write(workspace.join("note.txt"), "你好\n").expect("text file");
        std::fs::write(workspace.join("pic.png"), b"\x89PNG\r\n\x1a\nDATA").expect("png file");
        std::fs::write(workspace.join("data.bin"), [0_u8, 1, 2, 3]).expect("binary file");
        std::fs::write(temp.path().join("outside.txt"), "secret").expect("outside file");

        let text = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "note.txt"}),
        );
        assert_eq!(text["kind"], "text");
        assert_eq!(text["name"], "note.txt");
        assert_eq!(text["text"], "你好\n");

        let image = call_json(&mut plugin, "file_preview", &json!({"path": "pic.png"}));
        assert_eq!(image["kind"], "image");
        assert!(image["data_url"]
            .as_str()
            .expect("data url")
            .starts_with("data:image/png;base64,"));

        let large = image::RgbImage::from_fn(1200, 900, |x, y| {
            let mut value = (x as u32)
                .wrapping_mul(0x9E37_79B1)
                ^ (y as u32).wrapping_mul(0x85EB_CA77)
                ^ 0xA5A5_A5A5;
            value ^= value >> 16;
            value = value.wrapping_mul(0x7FEB_352D);
            value ^= value >> 15;
            image::Rgb([value as u8, (value >> 8) as u8, (value >> 16) as u8])
        });
        large.save(workspace.join("large.png")).expect("large png");
        assert!(
            std::fs::metadata(workspace.join("large.png"))
                .expect("large metadata")
                .len()
                > PREVIEW_MAX_BYTES
        );
        let large_preview =
            call_json(&mut plugin, "file_preview", &json!({"path": "large.png"}));
        assert_eq!(large_preview["kind"], "image");
        assert_eq!(large_preview["preview_resized"], json!(true));
        let large_url = large_preview["data_url"].as_str().expect("large data url");
        assert!(large_url.starts_with("data:image/jpeg;base64,"));
        assert!(large_url.len() < 1024 * 1024, "preview must fit one frame");

        std::env::set_var("SVCD_TEMP_DIR", temp.path());
        let blob = plugin.call(
            "file_blob",
            &json!({"session_id": state["session_id"], "path": "large.png"}),
        );
        std::env::remove_var("SVCD_TEMP_DIR");
        let ToolOutcome::Blob {
            path: blob_path,
            name: blob_name,
            mime_type,
        } = blob
        else {
            panic!("file_blob should return a blob");
        };
        assert_eq!(blob_name, "large.png");
        assert_eq!(mime_type, "image/png");
        assert_eq!(
            std::fs::read(&blob_path).expect("blob bytes"),
            std::fs::read(workspace.join("large.png")).expect("original bytes"),
            "file_blob must stream the original file without resizing"
        );

        let binary = call_json(&mut plugin, "file_preview", &json!({"path": "data.bin"}));
        assert_eq!(binary["kind"], "other");
        assert!(binary.get("text").is_none());
        assert!(binary.get("data_url").is_none());

        let external_root = temp.path().to_string_lossy().to_string();
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "outside.txt", "workspace": external_root}),
        ) else {
            panic!("workspace override outside session must reject");
        };
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "../outside.txt", "workspace": "relative-root"}),
        ) else {
            panic!("relative workspace override should reject");
        };

        let download = call_json(&mut plugin, "file_download", &json!({"path": "note.txt"}));
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("你好\n")
        );
        assert_eq!(download["name"], "note.txt");

        for (name, args) in [
            ("file_preview", json!({"path": "../outside.txt"})),
            (
                "file_preview",
                json!({"path": temp.path().join("outside.txt")}),
            ),
            ("file_preview", json!({"path": "missing.txt"})),
            ("file_preview", json!({"path": "."})),
            (
                "file_download",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            (
                "reveal_path",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            ("reveal_path", json!({"path": "../outside.txt"})),
        ] {
            let ToolOutcome::Error(_) = plugin.call(name, &args) else {
                panic!("{name} should reject {args:?}");
            };
        }
    }

    #[test]
    fn full_access_session_previews_and_downloads_files_outside_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let outside = temp.path().join("outside.txt");
        std::fs::write(&outside, "outside").expect("outside file");
        let relative_outside = temp.path().join("workspace").join("relative.txt");
        std::fs::write(&relative_outside, "relative").expect("relative outside file");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "full_access"}),
        );
        let absolute = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(absolute["kind"], "text");
        assert_eq!(absolute["text"], "outside");
        let relative = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "../relative.txt"}),
        );
        assert_eq!(relative["text"], "relative");
        let download = call_json(
            &mut plugin,
            "file_download",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("outside")
        );
        // 切到另一项目的新会话后，原 full_access 会话不在活动状态，也应能打开工作区外文件。
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let inactive = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(inactive["text"], "outside");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "workspace_write"}),
        );
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        ) else {
            panic!("workspace_write session should reject workspace-outside files");
        };
    }

    #[test]
    fn explicit_registered_workspace_opens_after_session_worktree_is_removed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_workspace = temp.path().join("workspace").join("default");
        assert!(session_workspace.is_dir(), "default session workspace");

        call_json(&mut plugin, "project_create", &json!({"name": "tracker"}));
        let tracker_workspace = temp.path().join("workspace").join("tracker");
        let map_path = tracker_workspace.join("map.md");
        std::fs::write(&map_path, "# map").expect("map file");

        // 模拟 ticket 工作树清理：会话记录还在，但 session_workspace 已不存在。
        std::fs::remove_dir_all(&session_workspace).expect("remove session workspace");
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({
                "session_id": state["session_id"],
                "path": map_path,
            }),
        ) else {
            panic!("missing session workspace should still reject without an override");
        };

        let preview = call_json(
            &mut plugin,
            "file_preview",
            &json!({
                "session_id": state["session_id"],
                "path": map_path,
                "workspace": tracker_workspace,
            }),
        );
        assert_eq!(preview["kind"], "text");
        assert_eq!(preview["text"], "# map");

        std::env::set_var("SVCD_TEMP_DIR", temp.path());
        let blob = plugin.call(
            "file_blob",
            &json!({
                "session_id": state["session_id"],
                "path": map_path,
                "workspace": tracker_workspace,
            }),
        );
        std::env::remove_var("SVCD_TEMP_DIR");
        let ToolOutcome::Blob { name, .. } = blob else {
            panic!("registered workspace should allow opening a file after session worktree removal");
        };
        assert_eq!(name, "map.md");
    }

    #[test]
    fn file_exists_checks_presence_without_reading_and_keeps_workspace_guard() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let workspace = temp.path().join("workspace").join("default");
        std::fs::write(workspace.join("present.txt"), "present").expect("present file");
        std::fs::write(
            temp.path().join("workspace").join("outside.txt"),
            "secret",
        )
        .expect("outside file");
        let present = call_json(
            &mut plugin,
            "file_exists",
            &json!({"session_id": state["session_id"], "path": "present.txt"}),
        );
        assert_eq!(present["exists"], json!(true));
        assert_eq!(present["kind"], json!("file"));
        assert_eq!(present["size"], json!(7));
        let missing = call_json(
            &mut plugin,
            "file_exists",
            &json!({"session_id": state["session_id"], "path": "missing.txt"}),
        );
        assert_eq!(missing["exists"], json!(false));
        let ToolOutcome::Error(_) = plugin.call(
            "file_exists",
            &json!({"session_id": state["session_id"], "path": "../outside.txt"}),
        ) else {
            panic!("file_exists must keep the workspace guard");
        };
    }
