import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import TextField from "webxui/components/TextField.js";

var rest_excludes = new Set(['$$slots', '$$events', '$$legacy', 'value', 'rows']);

export default function Textarea($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		rows = $.prop($$props, 'rows', 3, 3),
		rest = $.rest_props($$props, rest_excludes);

	TextField($$anchor, $.spread_props(() => rest, {
		multiline: true,
		get rows() {
			return rows();
		},

		get value() {
			return value();
		},

		set value($$value) {
			value($$value);
		}
	}));

	$.pop();
}
