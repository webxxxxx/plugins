import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Page from "webxui/pages/ContactFormPage.js";
import pageData from "webxui/data/contact-form.js";
import { onDestroy, onMount } from "svelte";
import { bindAotLifecycle, hydrateAotData, persistAotData } from "webxui/host/aot.js";

export default function Contact_form_host($$anchor, $$props) {
	$.push($$props, true);

	let ssr = $.prop($$props, 'ssr', 3, false);

	// 首屏固定用 snapshot.dataModel；浏览器恢复放到 onMount，保证 SSR hydration 一致。
	let data = $.state($.proxy(pageData));

	const keyOptions = $$props.key === undefined ? {} : { key: $$props.key };
	const browser = !ssr() && typeof window !== "undefined";

	const stopPersist = browser
		? persistAotData("contact-form", () => $.get(data), keyOptions)
		: () => {};

	onMount(() => {
		if (!browser) return;

		const restored = hydrateAotData("contact-form", pageData, keyOptions);

		$.set(data, restored, true);
	});

	const stopLifecycle = browser ? bindAotLifecycle("contact-form") : () => {};

	if (browser) {
		onDestroy(() => {
			stopPersist();
			stopLifecycle();
		});
	}

	function onAction(name, context, source) {
		window.dispatchEvent(new CustomEvent("a2ui-action", { detail: { name, context, source } }));
	}

	function onFunctionCall(name, args, source) {
		window.dispatchEvent(new CustomEvent("a2ui-function-call", { detail: { name, args, source } }));
	}

	Page($$anchor, {
		onAction,
		onFunctionCall,
		get data() {
			return $.get(data);
		},

		set data($$value) {
			$.set(data, $$value, true);
		}
	});

	$.pop();
}
