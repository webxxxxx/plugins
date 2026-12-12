import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Button from "webxui/components/Button.js";
import Card from "webxui/components/Card.js";
import Column from "webxui/components/Column.js";
import Row from "webxui/components/Row.js";
import Text from "webxui/components/Text.js";
import TextField from "webxui/components/TextField.js";

var root = $.from_html(`<!> <!>`, 1);
var root_1 = $.from_html(`<!> <!> <!>`, 1);

export default function ChatCardPage($$anchor, $$props) {
	$.push($$props, true);

	let data = $.prop($$props, 'data', 15);

	Column($$anchor, {
		children: ($$anchor, $$slotProps) => {
			var fragment_1 = root_1();
			var node = $.first_child(fragment_1);

			Row(node, {
				gap: 8,
				children: ($$anchor, $$slotProps) => {
					var fragment_2 = root();
					var node_1 = $.first_child(fragment_2);

					Text(node_1, {
						get text() {
							return data().title;
						},
						variant: 'body'
					});

					var node_2 = $.sibling(node_1, 2);

					Text(node_2, { text: 'AI', variant: 'caption' });
					$.append($$anchor, fragment_2);
				},
				$$slots: { default: true }
			});

			var node_3 = $.sibling(node, 2);

			Card(node_3, {
				children: ($$anchor, $$slotProps) => {
					Text($$anchor, {
						get text() {
							return data().message;
						}
					});
				},
				$$slots: { default: true }
			});

			var node_4 = $.sibling(node_3, 2);

			Row(node_4, {
				gap: 8,
				children: ($$anchor, $$slotProps) => {
					var fragment_4 = root();
					var node_5 = $.first_child(fragment_4);

					TextField(node_5, {
						label: '输入',
						placeholder: '输入消息',
						actions: {
							submit: (context = {}) => $$props.onAction?.("submit", context, { surfaceId: "chat-card", sourceComponentId: "input" })
						},

						get value() {
							return data().draft;
						},

						set value($$value) {
							data(data().draft = $$value, true);
						}
					});

					var node_6 = $.sibling(node_5, 2);

					Button(node_6, {
						variant: 'primary',
						actions: {
							action: () => $$props.onAction?.("send", undefined, { surfaceId: "chat-card", sourceComponentId: "send" })
						},

						children: ($$anchor, $$slotProps) => {
							Text($$anchor, { text: '发送' });
						},
						$$slots: { default: true }
					});

					$.append($$anchor, fragment_4);
				},
				$$slots: { default: true }
			});

			$.append($$anchor, fragment_1);
		},
		$$slots: { default: true }
	});

	$.pop();
}
