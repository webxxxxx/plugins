/* WebXUI 标准应用后端（C）。
 *
 * ping / state / bootstrap 由 SDK 的 webxui_app_runtime.h 提供；
 * 自定义能力写在自己的 handler 里，并在 package/manifest.json 声明。 */
#include <stdio.h>

#include "svcd_plugin.h"
#include "webxui_app_runtime.h"

static const char *const CAPABILITIES[] = {"ping", "state", "bootstrap", NULL};

static svcd_outcome handle(const char *name, const char *args_json, void *user) {
    if (webxui_app_is_builtin(name)) {
        return webxui_app_handle(name, args_json, user);
    }
    return svcd_error("unknown tool");
}

int main(void) {
    svcd_context context;
    svcd_context_init(&context);
    webxui_app_init(&context);
    return svcd_serve(&context, handle, NULL, CAPABILITIES);
}
