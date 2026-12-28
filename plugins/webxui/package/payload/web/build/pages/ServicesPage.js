import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Approve from "webxui/components/Approve.js";
import Chart from "webxui/components/Chart.js";
import Column from "webxui/components/Column.js";
import List from "webxui/components/List.js";
import Row from "webxui/components/Row.js";
import Text from "webxui/components/Text.js";

var root = $.from_html(`<!> <!>`, 1);
var root_1 = $.from_html(`<!> <!> <!> <!> <!>`, 1);

export default function ServicesPage($$anchor, $$props) {
	$.push($$props, true);

	Column($$anchor, {
		gap: 12,
		children: ($$anchor, $$slotProps) => {
			var fragment_1 = root_1();
			var node = $.first_child(fragment_1);

			Text(node, {
				get text() {
					return $$props.data.heading;
				},
				variant: 'body'
			});

			var node_1 = $.sibling(node, 2);

			{
				var consequent = ($$anchor) => {
					Text($$anchor, { text: '全部正常', variant: 'caption' });
				};

				$.if(node_1, ($$render) => {
					if ($$props.data.showHealth) $$render(consequent);
				});
			}

			var node_2 = $.sibling(node_1, 2);

			Chart(node_2, {
				title: '请求分布',
				get series() {
					return $$props.data.series;
				},
				height: 180
			});

			var node_3 = $.sibling(node_2, 2);

			Approve(node_3, {
				label: '批准发布',
				actions: {
					approve: () => $$props.onAction?.("approve-release", { "plan": "pro" }, { surfaceId: "services", sourceComponentId: "approval" })
				},

				children: ($$anchor, $$slotProps) => {
					Text($$anchor, { text: '发布到生产环境？' });
				},
				$$slots: { default: true }
			});

			var node_4 = $.sibling(node_3, 2);

			List(node_4, {
				actions: {
					itemClick: (context = {}) => $$props.onAction?.("itemClick", context, { surfaceId: "services", sourceComponentId: "list" })
				},

				children: ($$anchor, $$slotProps) => {
					var fragment_4 = $.comment();
					var node_5 = $.first_child(fragment_4);

					$.each(node_5, 17, () => $$props.data.services, $.index, ($$anchor, item) => {
						var fragment_5 = $.comment();
						var node_6 = $.first_child(fragment_5);

						{
							var consequent_1 = ($$anchor) => {
								Row($$anchor, {
									gap: 8,
									children: ($$anchor, $$slotProps) => {
										var fragment_7 = root();
										var node_7 = $.first_child(fragment_7);

										Text(node_7, {
											get text() {
												return $.get(item).name;
											}
										});

										var node_8 = $.sibling(node_7, 2);

										Text(node_8, {
											get text() {
												return $.get(item).status;
											},
											variant: 'caption'
										});

										$.append($$anchor, fragment_7);
									},
									$$slots: { default: true }
								});
							};

							$.if(node_6, ($$render) => {
								if ($.get(item).enabled) $$render(consequent_1);
							});
						}

						$.append($$anchor, fragment_5);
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
