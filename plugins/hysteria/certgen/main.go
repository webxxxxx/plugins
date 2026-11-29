// Command hysteria-certgen 给 hysteria 插件生成自签 TLS 证书和随机密码。
//
// 为什么包里要自带：插件跑在用户的机器上，那里未必有 openssl，连 od 可能都
// 没有（两者都没有时 hysteria2 就只能起不来，因为入站必须要一对 cert/key）。
// 这里只用 Go 标准库，交叉编译不需要 cgo，所以每个平台都能随包带一个。
//
//	hysteria-certgen cert <cert.pem> <key.pem>   # RSA 2048，自签，10 年
//	hysteria-certgen hex [字节数]                # 默认 16 字节，输出小写十六进制
//	hysteria-certgen check [<配置文件>]          # 只校验配置结构，不启动内核
package main

import (
	"crypto/rand"
	"crypto/rsa"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"math"
	"math/big"
	"os"
	"strconv"
	"strings"
	"time"
)

// commonName 和以前 openssl 生成的证书保持一致，客户端跳校验或按指纹 pin 都不受影响。
const commonName = "svcd-hysteria"

// knownPlaceholders 是 hysteria.sh 渲染时会替换掉的三个占位符。写错了（@CERTT@）
// 不会被替换，内核启动时才报一句「文件不存在」，所以 check 在这里拦下来。
var knownPlaceholders = []string{"@PASSWORD@", "@CERT@", "@KEY@"}

func isKnownPlaceholder(token string) bool {
	for _, known := range knownPlaceholders {
		if known == token {
			return true
		}
	}
	return false
}

func main() {
	if len(os.Args) < 2 {
		usage()
	}
	var err error
	switch os.Args[1] {
	case "cert":
		if len(os.Args) != 4 {
			usage()
		}
		err = writeCert(os.Args[2], os.Args[3])
	case "hex":
		count := 16
		if len(os.Args) > 2 {
			if count, err = parseCount(os.Args[2]); err != nil {
				fmt.Fprintf(os.Stderr, "hysteria-certgen: %v\n", err)
				os.Exit(2)
			}
		}
		err = writeHex(count, os.Stdout)
	case "check":
		path := ""
		if len(os.Args) > 2 {
			path = os.Args[2]
		}
		var summary string
		if summary, err = checkConfig(path); err == nil {
			fmt.Println(summary)
			return
		}
	default:
		usage()
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "hysteria-certgen: %v\n", err)
		os.Exit(1)
	}
}

func usage() {
	fmt.Fprint(os.Stderr, "usage: hysteria-certgen cert <cert.pem> <key.pem>\n"+
		"       hysteria-certgen hex [bytes]\n"+
		"       hysteria-certgen check [<config.json>]\n")
	os.Exit(2)
}

func parseCount(text string) (int, error) {
	count, err := strconv.Atoi(text)
	if err != nil || count < 1 || count > 256 {
		return 0, fmt.Errorf("字节数必须是 1..256：%q", text)
	}
	return count, nil
}

// checkConfig 只校验结构，不启动内核。
//
// mini-sb-agent 没有「只解析不启动」的那种模式（它的 flag 只有配置路径、panel、
// 限速这些），所以这里不假装跑一遍内核：它管的是「hysteria.sh 渲染 + 内核读」这条路
// 会在哪里断——JSON 能不能解析、入站有没有、hy2 要的 cert/key 写了没有、占位符拼错了
// 没有、端口在不在范围里。协议层面的错误只有内核能发现。
func checkConfig(path string) (string, error) {
	if path == "" {
		// 宿主跑 configCheck 时把候选文件放进 SVCD_CONFIG；手跑时退回工作目录下的
		// config（宿主跑 check 时的 cwd 就是版本目录）。
		path = os.Getenv("SVCD_CONFIG")
		if path == "" {
			path = "config"
		}
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return "", fmt.Errorf("读不了配置文件 %s：%w", path, err)
	}

	var root map[string]json.RawMessage
	if err := json.Unmarshal(raw, &root); err != nil {
		return "", fmt.Errorf("%s 不是合法的 JSON 对象：%w", path, err)
	}
	// 占位符那一步要看解出来的字符串值，json.RawMessage 的树走不到里面。
	var tree any
	if err := json.Unmarshal(raw, &tree); err != nil {
		return "", fmt.Errorf("%s 不是合法的 JSON 对象：%w", path, err)
	}
	var unknown []string
	var used []string
	collectPlaceholders(tree, &unknown, &used)
	if len(unknown) > 0 {
		return "", fmt.Errorf("%s：不认识的占位符 %s（只认 %s）",
			path, strings.Join(unknown, " "), strings.Join(knownPlaceholders, " / "))
	}

	inbounds, ok := jsonArray(root["inbounds"])
	if !ok || len(inbounds) == 0 {
		return "", errors.New(path + "：inbounds 至少要有一个入口（模板里是 hysteria2）")
	}
	first, ok := jsonObject(inbounds[0])
	if !ok {
		return "", errors.New(path + "：inbounds[0] 必须是一个对象")
	}
	kind, _ := jsonString(first["type"])
	if kind == "" {
		return "", errors.New(path + "：inbounds[0].type 没写（hysteria2 / socks / http …）")
	}

	port := 0
	if rawPort, present := first["listen_port"]; present {
		if port, err = jsonPort(rawPort); err != nil {
			return "", fmt.Errorf("%s：inbounds[0].listen_port %w", path, err)
		}
	}

	if kind == "hysteria2" {
		tls, ok := jsonObject(first["tls"])
		if !ok {
			return "", errors.New(path + "：hysteria2 入口必须带 tls（证书和私钥）")
		}
		for _, key := range []string{"certificate_path", "key_path"} {
			value, _ := jsonString(tls[key])
			if value == "" {
				return "", fmt.Errorf("%s：hysteria2 的 tls.%s 没写", path, key)
			}
		}
		if users, present := first["users"]; present {
			list, ok := jsonArray(users)
			if !ok || len(list) == 0 {
				return "", errors.New(path + "：users 写了就得是非空列表（至少一个用户）")
			}
			for index, item := range list {
				user, ok := jsonObject(item)
				if !ok {
					return "", fmt.Errorf("%s：users[%d] 必须是一个对象", path, index)
				}
				if password, _ := jsonString(user["password"]); password == "" {
					return "", fmt.Errorf("%s：users[%d].password 没写", path, index)
				}
			}
		}
	}

	summary := fmt.Sprintf("ok: %d 个入口，inbounds[0] %s", len(inbounds), kind)
	if port > 0 {
		summary += fmt.Sprintf(" :%d", port)
	}
	if len(used) > 0 {
		summary += "，占位符 " + strings.Join(used, " ")
	}
	return summary, nil
}

// collectPlaceholders 走一遍解析出来的值，收 @NAME@ 记号。
//
// 只看字符串值：占位符写在引号外面的话 JSON 根本解析不了，上面已经报过了。这样也不会
// 把键名里的字符误读成占位符。
func collectPlaceholders(value any, unknown, used *[]string) {
	switch typed := value.(type) {
	case map[string]any:
		for _, child := range typed {
			collectPlaceholders(child, unknown, used)
		}
	case []any:
		for _, child := range typed {
			collectPlaceholders(child, unknown, used)
		}
	case string:
		for _, token := range placeholderTokensIn(typed) {
			target := used
			if !isKnownPlaceholder(token) {
				target = unknown
			}
			if !contains(*target, token) {
				*target = append(*target, token)
			}
		}
	}
}

// placeholderTokensIn 找出一个字符串里所有形如 @NAME@ 的记号（大写字母、数字、下划线）。
func placeholderTokensIn(text string) []string {
	var found []string
	for i := 0; i < len(text); i++ {
		if text[i] != '@' {
			continue
		}
		end := -1
		for j := i + 1; j < len(text); j++ {
			character := text[j]
			if character == '@' {
				end = j
				break
			}
			isName := (character >= 'A' && character <= 'Z') ||
				(character >= '0' && character <= '9') || character == '_'
			if !isName {
				break
			}
		}
		if end <= i+1 {
			continue
		}
		token := text[i : end+1]
		if !contains(found, token) {
			found = append(found, token)
		}
		i = end
	}
	return found
}

func contains(items []string, want string) bool {
	for _, item := range items {
		if item == want {
			return true
		}
	}
	return false
}

func jsonObject(raw json.RawMessage) (map[string]json.RawMessage, bool) {
	var value map[string]json.RawMessage
	if len(raw) == 0 || json.Unmarshal(raw, &value) != nil {
		return nil, false
	}
	return value, true
}

func jsonArray(raw json.RawMessage) ([]json.RawMessage, bool) {
	var value []json.RawMessage
	if len(raw) == 0 || json.Unmarshal(raw, &value) != nil {
		return nil, false
	}
	return value, true
}

func jsonString(raw json.RawMessage) (string, bool) {
	var value string
	if len(raw) == 0 || json.Unmarshal(raw, &value) != nil {
		return "", false
	}
	return value, true
}

// jsonPort 只收 1..65535 的整数：小数、字符串、0 都是写错了。`json.Number` 会把
// "8443" 这种字符串也当成数字，所以这里解成 any 再按 float64 判断。
func jsonPort(raw json.RawMessage) (int, error) {
	var value any
	if err := json.Unmarshal(raw, &value); err != nil {
		return 0, errors.New("必须是整数")
	}
	number, ok := value.(float64)
	if !ok {
		return 0, fmt.Errorf("必须是整数（现在是 %v）", value)
	}
	if number != math.Trunc(number) {
		return 0, fmt.Errorf("必须是整数（现在是 %v）", number)
	}
	port := int(number)
	if port < 1 || port > 65535 {
		return 0, fmt.Errorf("不在 1..65535（现在是 %d）", port)
	}
	return port, nil
}

// writeCert 写一对 RSA 2048 自签证书。先写私钥再写证书：写到一半失败时
// hysteria.sh 看到两件没齐，下次启动会整体重来。
func writeCert(certPath, keyPath string) error {
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		return fmt.Errorf("生成私钥：%w", err)
	}
	serial, err := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 128))
	if err != nil {
		return fmt.Errorf("生成序列号：%w", err)
	}
	now := time.Now()
	template := x509.Certificate{
		SerialNumber:          serial,
		Subject:               pkix.Name{CommonName: commonName},
		NotBefore:             now.Add(-time.Hour),
		NotAfter:              now.AddDate(10, 0, 0),
		KeyUsage:              x509.KeyUsageDigitalSignature | x509.KeyUsageKeyEncipherment | x509.KeyUsageCertSign,
		ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		BasicConstraintsValid: true,
		IsCA:                  true,
		DNSNames:              []string{commonName},
	}
	der, err := x509.CreateCertificate(rand.Reader, &template, &template, &key.PublicKey, key)
	if err != nil {
		return fmt.Errorf("生成证书：%w", err)
	}
	keyPEM := pem.EncodeToMemory(&pem.Block{
		Type:  "RSA PRIVATE KEY",
		Bytes: x509.MarshalPKCS1PrivateKey(key),
	})
	if err := writeFile(keyPath, 0o600, keyPEM); err != nil {
		return fmt.Errorf("写私钥 %s：%w", keyPath, err)
	}
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	if err := writeFile(certPath, 0o644, certPEM); err != nil {
		return fmt.Errorf("写证书 %s：%w", certPath, err)
	}
	return nil
}

// writeFile 落盘后显式 chmod：umask 只收紧权限，这里要的是确定值。
func writeFile(path string, perm os.FileMode, data []byte) error {
	if err := os.WriteFile(path, data, perm); err != nil {
		return err
	}
	return os.Chmod(path, perm)
}

func writeHex(count int, out io.Writer) error {
	buf := make([]byte, count)
	if _, err := io.ReadFull(rand.Reader, buf); err != nil {
		return fmt.Errorf("取随机数：%w", err)
	}
	_, err := fmt.Fprintln(out, hex.EncodeToString(buf))
	return err
}
