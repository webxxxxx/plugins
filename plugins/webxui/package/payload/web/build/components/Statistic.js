import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'title',
	'value',
	'prefix',
	'suffix',
	'precision',
	'style',
	'width',
	'height',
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

var root = $.from_html(`<span class="wx-statistic-title svelte-nj8q4e"> </span>`);
var root_1 = $.from_html(`<span class="wx-statistic-affix svelte-nj8q4e"> </span>`);
var root_2 = $.from_html(`<div><!> <span class="wx-statistic-value svelte-nj8q4e"><!> <span class="wx-statistic-number svelte-nj8q4e"> </span> <!></span></div>`);

export default function Statistic($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 3, ""),
		prefix = $.prop($$props, 'prefix', 3, ""),
		suffix = $.prop($$props, 'suffix', 3, ""),
		rest = $.rest_props($$props, rest_excludes);

	const text = $.derived(() => {
		if (typeof value() === "number" && Number.isFinite(value())) {
			const digits = typeof $$props.precision === "number" && Number.isFinite($$props.precision)
				? Math.min(6, Math.max(0, Math.trunc($$props.precision)))
				: undefined;

			return digits === undefined ? String(value()) : value().toFixed(digits);
		}

		return String(value() ?? "");
	});

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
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
	));

	var div = root_2();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-statistic',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-nj8q4e'
	);

	var node = $.child(div);

	{
		var consequent = ($$anchor) => {
			var span = root();
			var text_1 = $.only_child(span, true);

			$.template_effect(() => $.set_text(text_1, $$props.title));
			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.title) $$render(consequent);
		});
	}

	var span_1 = $.sibling(node, 2);
	var node_1 = $.child(span_1);

	{
		var consequent_1 = ($$anchor) => {
			var span_2 = root_1();
			var text_2 = $.only_child(span_2, true);

			$.template_effect(() => $.set_text(text_2, prefix()));
			$.append($$anchor, span_2);
		};

		$.if(node_1, ($$render) => {
			if (prefix()) $$render(consequent_1);
		});
	}

	var span_3 = $.sibling(node_1, 2);
	var text_3 = $.only_child(span_3, true);
	var node_2 = $.sibling(span_3, 2);

	{
		var consequent_2 = ($$anchor) => {
			var span_4 = root_1();
			var text_4 = $.only_child(span_4, true);

			$.template_effect(() => $.set_text(text_4, suffix()));
			$.append($$anchor, span_4);
		};

		$.if(node_2, ($$render) => {
			if (suffix()) $$render(consequent_2);
		});
	}

	$.reset(span_1);
	$.reset(div);
	$.template_effect(() => $.set_text(text_3, $.get(text)));
	$.append($$anchor, div);
	$.pop();
}
