import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'title',
	'series',
	'height',
	'showValues',
	'style',
	'width',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<h3 class="wx-chart-title svelte-4hdxcg"> </h3>`);
var root_1 = $.from_html(`<span class="wx-chart-value svelte-4hdxcg"> </span>`);
var root_2 = $.from_html(`<div class="wx-chart-row svelte-4hdxcg" role="listitem"><span class="wx-chart-label svelte-4hdxcg"> </span> <span class="wx-chart-track svelte-4hdxcg"><span class="wx-chart-fill svelte-4hdxcg"></span></span> <!></div>`);
var root_3 = $.from_html(`<section><!> <div class="wx-chart-bars svelte-4hdxcg" role="list"></div></section>`);

export default function Chart($$anchor, $$props) {
	$.push($$props, true);

	let title = $.prop($$props, 'title', 3, ""),
		series = $.prop($$props, 'series', 27, () => $.proxy([])),
		height = $.prop($$props, 'height', 3, 240),
		showValues = $.prop($$props, 'showValues', 3, true),
		rest = $.rest_props($$props, rest_excludes);

	/** 是否显示每项的数值标签。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		// height 是图表的**最小**高度（内容可撑开），与拖边写 width 的语义一致。
		Number.isFinite(height()) && height() > 0 ? `min-height:${Math.trunc(height())}px` : ""
	));

	const max = $.derived(() => Math.max(1, ...series().map((item) => item.value)));
	var section = root_3();

	$.attribute_effect(
		section,
		($0, $1) => ({
			...rest,
			class: 'wx-chart',
			'data-show-values': showValues(),
			style: $0,
			'aria-label': title(),
			...$1
		}),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					minWidth: $$props.minWidth,
					minHeight: $$props.minHeight,
					maxWidth: $$props.maxWidth,
					maxHeight: $$props.maxHeight
				}),
				flexItemStyleOf({
					grow: $$props.grow,
					shrink: $$props.shrink,
					basis: $$props.basis,
					alignSelf: $$props.alignSelf,
					order: $$props.order,
					widthPercent: $$props.widthPercent,
					heightPercent: $$props.heightPercent
				})
			),
			() => accessibilityAttributes($$props.a11y)
		],
		void 0,
		void 0,
		'svelte-4hdxcg'
	);

	var node = $.child(section);

	{
		var consequent = ($$anchor) => {
			var h3 = root();
			var text = $.only_child(h3, true);

			$.template_effect(() => $.set_text(text, title()));
			$.append($$anchor, h3);
		};

		$.if(node, ($$render) => {
			if (title()) $$render(consequent);
		});
	}

	var div = $.sibling(node, 2);

	$.each(div, 21, series, (item) => item.label, ($$anchor, item) => {
		var div_1 = root_2();
		var span = $.child(div_1);
		var text_1 = $.only_child(span, true);
		var span_1 = $.sibling(span, 2);
		var span_2 = $.child(span_1);
		let styles;

		$.reset(span_1);

		var node_1 = $.sibling(span_1, 2);

		{
			var consequent_1 = ($$anchor) => {
				var span_3 = root_1();
				var text_2 = $.only_child(span_3, true);

				$.template_effect(() => $.set_text(text_2, $.get(item).value));
				$.append($$anchor, span_3);
			};

			$.if(node_1, ($$render) => {
				if (showValues()) $$render(consequent_1);
			});
		}

		$.reset(div_1);

		$.template_effect(
			($0) => {
				$.set_text(text_1, $.get(item).label);
				styles = $.set_style(span_2, '', styles, { width: $0 });
			},
			[
				() => `${Math.round($.get(item).value / $.get(max) * 1000) / 10}%`
			]
		);

		$.append($$anchor, div_1);
	});

	$.reset(div);
	$.reset(section);
	$.append($$anchor, section);
	$.pop();
}
