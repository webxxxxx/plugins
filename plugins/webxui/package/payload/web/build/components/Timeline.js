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
	'items',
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

var root = $.from_html(`<span class="wx-timeline-line svelte-1qpfbmr"></span>`);
var root_1 = $.from_html(`<span class="wx-timeline-time svelte-1qpfbmr"> </span>`);
var root_2 = $.from_html(`<span class="wx-timeline-title svelte-1qpfbmr"> </span>`);
var root_3 = $.from_html(`<span class="wx-timeline-description svelte-1qpfbmr"> </span>`);
var root_4 = $.from_html(`<li class="wx-timeline-item svelte-1qpfbmr"><span class="wx-timeline-rail svelte-1qpfbmr" aria-hidden="true"><span class="wx-timeline-dot svelte-1qpfbmr"></span> <!></span> <div class="wx-timeline-body svelte-1qpfbmr"><!> <!> <!></div></li>`);
var root_5 = $.from_html(`<ol></ol>`);

export default function Timeline($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		rest = $.rest_props($$props, rest_excludes);

	const entries = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((item) => {
			if (typeof item !== "object" || item === null) return [];

			const record = item;
			const tone = record.tone;

			return [
				{
					title: typeof record.title === "string" ? record.title : "",
					description: typeof record.description === "string" ? record.description : "",
					time: typeof record.time === "string" ? record.time : "",
					tone: tone === "success" || tone === "warning" || tone === "danger" ? tone : "default"
				}
			];
		});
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

	var ol = root_5();

	$.attribute_effect(
		ol,
		($0) => ({
			...rest,
			class: 'wx-timeline',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1qpfbmr'
	);

	$.each(ol, 21, () => $.get(entries), $.index, ($$anchor, entry, index) => {
		var li = root_4();
		var span = $.child(li);
		var node = $.sibling($.child(span), 2);

		{
			var consequent = ($$anchor) => {
				var span_1 = root();

				$.append($$anchor, span_1);
			};

			$.if(node, ($$render) => {
				if (index < $.get(entries).length - 1) $$render(consequent);
			});
		}

		$.reset(span);

		var div = $.sibling(span, 2);
		var node_1 = $.child(div);

		{
			var consequent_1 = ($$anchor) => {
				var span_2 = root_1();
				var text = $.only_child(span_2, true);

				$.template_effect(() => $.set_text(text, $.get(entry).time));
				$.append($$anchor, span_2);
			};

			$.if(node_1, ($$render) => {
				if ($.get(entry).time) $$render(consequent_1);
			});
		}

		var node_2 = $.sibling(node_1, 2);

		{
			var consequent_2 = ($$anchor) => {
				var span_3 = root_2();
				var text_1 = $.only_child(span_3, true);

				$.template_effect(() => $.set_text(text_1, $.get(entry).title));
				$.append($$anchor, span_3);
			};

			$.if(node_2, ($$render) => {
				if ($.get(entry).title) $$render(consequent_2);
			});
		}

		var node_3 = $.sibling(node_2, 2);

		{
			var consequent_3 = ($$anchor) => {
				var span_4 = root_3();
				var text_2 = $.only_child(span_4, true);

				$.template_effect(() => $.set_text(text_2, $.get(entry).description));
				$.append($$anchor, span_4);
			};

			$.if(node_3, ($$render) => {
				if ($.get(entry).description) $$render(consequent_3);
			});
		}

		$.reset(div);
		$.reset(li);
		$.template_effect(() => $.set_attribute(li, 'data-tone', $.get(entry).tone));
		$.append($$anchor, li);
	});

	$.reset(ol);
	$.append($$anchor, ol);
	$.pop();
}
