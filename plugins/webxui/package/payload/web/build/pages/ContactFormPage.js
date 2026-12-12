import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Button from "webxui/components/Button.js";
import Column from "webxui/components/Column.js";
import Text from "webxui/components/Text.js";
import TextField from "webxui/components/TextField.js";

var root = $.from_html(`<!> <!> <!> <!> <!> <!>`, 1);

export default function ContactFormPage($$anchor, $$props) {
	$.push($$props, true);

	let data = $.prop($$props, 'data', 15);

	Column($$anchor, {
		gap: 16,
		children: ($$anchor, $$slotProps) => {
			var fragment_1 = root();
			var node = $.first_child(fragment_1);

			Text(node, {
				get text() {
					return data().title;
				},
				variant: 'body'
			});

			var node_1 = $.sibling(node, 2);

			Text(node_1, { text: '留下邮箱，我们会尽快回复。', variant: 'caption' });

			var node_2 = $.sibling(node_1, 2);

			TextField(node_2, {
				label: '名字',
				placeholder: '你的名字',
				actions: {
					submit: (context = {}) => $$props.onAction?.("submit", context, { surfaceId: "contact-form", sourceComponentId: "name" })
				},

				get value() {
					return data().form.name;
				},

				set value($$value) {
					data(data().form.name = $$value, true);
				}
			});

			var node_3 = $.sibling(node_2, 2);

			Text(node_3, {
				get text() {
					return data().form.name;
				},
				variant: 'caption'
			});

			var node_4 = $.sibling(node_3, 2);

			TextField(node_4, {
				label: '邮箱',
				placeholder: 'you@example.com',
				actions: {
					submit: (context = {}) => $$props.onAction?.("submit", context, { surfaceId: "contact-form", sourceComponentId: "email" })
				},

				get value() {
					return data().form.email;
				},

				set value($$value) {
					data(data().form.email = $$value, true);
				}
			});

			var node_5 = $.sibling(node_4, 2);

			Button(node_5, {
				variant: 'primary',
				actions: {
					action: () => $$props.onAction?.("submit-contact", { "source": "contact-form" }, { surfaceId: "contact-form", sourceComponentId: "submit" })
				},

				children: ($$anchor, $$slotProps) => {
					Text($$anchor, { text: '提交' });
				},
				$$slots: { default: true }
			});

			$.append($$anchor, fragment_1);
		},
		$$slots: { default: true }
	});

	$.pop();
}
