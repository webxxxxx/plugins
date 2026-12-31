/* WebXUI C SDK runtime 的独立状态/协议测试。由 tools/sdk-stdio-test.py 编译运行。 */
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "svcd_plugin.h"
#include "webxui_app_runtime.h"

static void expect_ok(const char *name, const char *args, const char *needle) {
    svcd_outcome outcome = webxui_app_handle(name, args, NULL);
    assert(outcome.kind == 0);
    assert(outcome.text != NULL);
    if (needle != NULL && strstr(outcome.text, needle) == NULL) {
        fprintf(stderr, "%s: expected %s in %s\n", name, needle, outcome.text);
        abort();
    }
    svcd_outcome_free(&outcome);
}

static void expect_error(const char *name, const char *args, const char *needle) {
    svcd_outcome outcome = webxui_app_handle(name, args, NULL);
    assert(outcome.kind == 1);
    assert(outcome.text != NULL);
    if (needle != NULL && strstr(outcome.text, needle) == NULL) {
        fprintf(stderr, "%s: expected %s in %s\n", name, needle, outcome.text);
        abort();
    }
    svcd_outcome_free(&outcome);
}

int main(int argc, char **argv) {
    assert(argc == 2);
#ifdef _WIN32
    _putenv_s("SVCD_PLUGIN_DIR", argv[1]);
    _putenv_s("SVCD_PLUGIN_TOKEN", "fixture-token");
#else
    setenv("SVCD_PLUGIN_DIR", argv[1], 1);
    setenv("SVCD_PLUGIN_TOKEN", "fixture-token", 1);
#endif
    svcd_context context;
    svcd_context_init(&context);
    webxui_app_init(&context);
    assert(svcd_peer_token[0] != '\0');
    const char *token = getenv("SVCD_PLUGIN_TOKEN");
    assert(token == NULL || token[0] == '\0');
    assert(webxui_app_is_builtin("state"));
    assert(!webxui_app_is_builtin("custom"));

    expect_ok("ping", "{\"message\":\"hi\"}", "\"message\":\"hi\"");
    expect_ok(
        "state",
        "{\"op\":\"save\",\"state\":{\"title\":\"old\",\"nested\":{\"count\":1},\"rows\":[]}}",
        "\"persisted\":true");
    expect_ok("state", "{\"op\":\"load\"}", "\"title\":\"old\"");
    expect_ok("state", "{\"op\":\"get\",\"path\":\"/nested/count\"}", "\"value\":1");
    expect_ok(
        "state",
        "{\"op\":\"set\",\"path\":\"/rows/2/name\",\"value\":\"x\"}",
        "\"rows\":[null,null,{\"name\":\"x\"}]");
    expect_ok(
        "state",
        "{\"op\":\"patch\",\"patch\":{\"nested\":{\"count\":3,\"extra\":true},\"title\":null}}",
        "\"extra\":true");
    expect_ok("state", "{\"op\":\"get\",\"path\":\"/nested/extra\"}", "\"value\":true");
    expect_error("state", "{\"op\":\"get\",\"path\":\"bad\"}", "JSON Pointer");
    expect_error("state", "{\"op\":\"get\"}", "需要 path");
    expect_ok("state", "{\"op\":\"delete\"}", "\"ok\":true");
    expect_ok("state", "{\"op\":\"load\"}", "\"state\":null");

    FILE *capture = tmpfile();
    assert(capture != NULL);
    svcd_protocol_out = capture;
    expect_ok(
        "bootstrap",
        "{\"database\":\"webxui/apps/demo.db\",\"migrations\":[{\"version\":1,\"name\":\"create\",\"sql\":\"CREATE TABLE t (id TEXT);\"}]}",
        "\"queued\":true");
    fflush(capture);
    rewind(capture);
    char frame[4096];
    assert(fgets(frame, sizeof frame, capture) != NULL);
    assert(strstr(frame, "\"method\":\"svcd.call\"") != NULL);
    assert(strstr(frame, "\"service\":\"turso\"") != NULL);
    assert(strstr(frame, "\"capability\":\"migrate\"") != NULL);
    assert(strstr(frame, "\"token\":\"fixture-token\"") != NULL);
    assert(strstr(frame, "webxui/apps/demo.db") != NULL);
    fclose(capture);
    svcd_protocol_out = NULL;
    printf("C webxui runtime ok\n");
    return 0;
}
