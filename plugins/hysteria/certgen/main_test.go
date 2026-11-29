package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 一份最小的 hy2 配置：只想验 check 的结构规则，不想让用例被模板的细节绑住。
const goodConfig = `{
  "inbounds": [
    {
      "type": "hysteria2",
      "listen_port": 8443,
      "users": [{"name": "0", "password": "@PASSWORD@"}],
      "tls": {"enabled": true, "certificate_path": "@CERT@", "key_path": "@KEY@"}
    }
  ]
}`

func writeConfig(t *testing.T, body string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "config")
	if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestCheckAcceptsTheShippedShape(t *testing.T) {
	summary, err := checkConfig(writeConfig(t, goodConfig))
	if err != nil {
		t.Fatalf("好配置被拒：%v", err)
	}
	if !strings.Contains(summary, "hysteria2") || !strings.Contains(summary, ":8443") {
		t.Fatalf("摘要没说清入口和端口：%s", summary)
	}
	if !strings.Contains(summary, "@CERT@") {
		t.Fatalf("摘要没提占位符：%s", summary)
	}
}

func TestCheckRejectsBrokenConfigs(t *testing.T) {
	cases := []struct {
		name   string
		body   string
		expect string
	}{
		{"不是 JSON", `{ not json`, "不是合法的 JSON"},
		{"顶层不是对象", `[]`, "不是合法的 JSON"},
		{"没有入口", `{"inbounds": []}`, "至少要有一个入口"},
		{"入口不是对象", `{"inbounds": [42]}`, "必须是一个对象"},
		{"没写 type", `{"inbounds": [{"listen_port": 8443}]}`, "type 没写"},
		{"端口越界", strings.Replace(goodConfig, "8443", "70000", 1), "不在 1..65535"},
		{"端口是字符串", strings.Replace(goodConfig, "8443", `"8443"`, 1), "必须是整数"},
		{"hy2 没 tls", `{"inbounds": [{"type": "hysteria2"}]}`, "必须带 tls"},
		{"hy2 没证书", strings.Replace(goodConfig, `"certificate_path": "@CERT@", `, "", 1), "tls.certificate_path 没写"},
		{"users 为空", strings.Replace(goodConfig, `[{"name": "0", "password": "@PASSWORD@"}]`, `[]`, 1), "非空列表"},
		{"用户没密码", strings.Replace(goodConfig, `"password": "@PASSWORD@"`, `"password": ""`, 1), "password 没写"},
		{"占位符拼错", strings.Replace(goodConfig, "@KEY@", "@KEYY@", 1), "不认识的占位符"},
	}
	for _, testCase := range cases {
		t.Run(testCase.name, func(t *testing.T) {
			_, err := checkConfig(writeConfig(t, testCase.body))
			if err == nil {
				t.Fatal("坏配置通过了")
			}
			if !strings.Contains(err.Error(), testCase.expect) {
				t.Fatalf("报错没说清：%v（想要包含 %q）", err, testCase.expect)
			}
		})
	}
}

// 手跑时没有 SVCD_CONFIG：退回 cwd 下的 config（宿主跑 check 时 cwd 就是版本目录）。
func TestCheckFallsBackToTheWorkingDirectory(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "config"), []byte(goodConfig), 0o600); err != nil {
		t.Fatal(err)
	}
	previous, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Chdir(dir); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chdir(previous) })
	t.Setenv("SVCD_CONFIG", "")
	if _, err := checkConfig(""); err != nil {
		t.Fatalf("cwd 下的 config 应该能用：%v", err)
	}
}

func TestPlaceholderTokensOnlyMatchTheShapeWeUse(t *testing.T) {
	got := placeholderTokensIn("x @A_1@ y @lower@ z a@B@c")
	want := []string{"@A_1@", "@B@"}
	if strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("记号的边界认错了：%v", got)
	}
}
