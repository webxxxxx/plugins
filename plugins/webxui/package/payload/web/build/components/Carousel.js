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
	'value',
	'loop',
	'allPanels',
	'panels',
	'panel',
	'actions',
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

var root = $.from_html(`<div><!></div>`);
var root_1 = $.from_html(`<button type="button"></button>`);
var root_2 = $.from_html(`<button type="button" class="wx-carousel-nav is-prev svelte-a2ldm" aria-label="上一张">‹</button> <button type="button" class="wx-carousel-nav is-next svelte-a2ldm" aria-label="下一张">›</button> <div class="wx-carousel-dots svelte-a2ldm"></div>`, 1);
var root_3 = $.from_html(`<div><div class="wx-carousel-viewport svelte-a2ldm" aria-live="polite"><!></div> <!></div>`);

export default function Carousel($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		value = $.prop($$props, 'value', 15, 0),
		loop = $.prop($$props, 'loop', 3, true),
		allPanels = $.prop($$props, 'allPanels', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** AOT vanilla：SSR 全部面板，客户端用 hidden 切换。 */
	const slides = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((entry, index) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;

			return [
				{
					key: typeof record.key === "string" && record.key !== "" ? record.key : String(index),
					title: typeof record.title === "string" ? record.title : ""
				}
			];
		});
	});

	const active = $.derived(() => $.get(slides).length === 0
		? 0
		: Math.min(Math.max(0, Math.trunc(value())), $.get(slides).length - 1));

	function go(next) {
		if ($.get(slides).length === 0) return;

		let index = next;

		if (loop()) index = (index % $.get(slides).length + $.get(slides).length) % $.get(slides).length; else index = Math.min($.get(slides).length - 1, Math.max(0, index));
		if (index === $.get(active)) return;

		value(index);
		$$props.actions?.change?.({ index });
	}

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

	var div = root_3();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-carousel',
			'data-carousel-loop': loop(),
			role: 'region',
			'aria-roledescription': '轮播',
			'aria-label': '轮播',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-a2ldm'
	);

	var div_1 = $.child(div);
	var node = $.child(div_1);

	{
		var consequent_1 = ($$anchor) => {
			var fragment = $.comment();
			var node_1 = $.first_child(fragment);

			$.each(node_1, 19, () => $.get(slides), (slide) => slide.key, ($$anchor, slide, index) => {
				var div_2 = root();
				var node_2 = $.child(div_2);

				{
					var consequent = ($$anchor) => {
						var fragment_1 = $.comment();
						var node_3 = $.first_child(fragment_1);

						$.snippet(node_3, () => $$props.panels[$.get(index)]);
						$.append($$anchor, fragment_1);
					};

					var alternate = ($$anchor) => {
						var fragment_2 = $.comment();
						var node_4 = $.first_child(fragment_2);

						$.snippet(node_4, () => $$props.panel ?? $.noop, () => $.get(index));
						$.append($$anchor, fragment_2);
					};

					$.if(node_2, ($$render) => {
						if ($$props.panels?.[$.get(index)] !== undefined) $$render(consequent); else $$render(alternate, -1);
					});
				}

				$.reset(div_2);

				$.template_effect(() => {
					$.set_attribute(div_2, 'data-carousel-panel', $.get(index));
					$.set_attribute(div_2, 'hidden', $.get(index) !== $.get(active));
				});

				$.append($$anchor, div_2);
			});

			$.append($$anchor, fragment);
		};

		var consequent_2 = ($$anchor) => {
			var fragment_3 = $.comment();
			var node_5 = $.first_child(fragment_3);

			$.snippet(node_5, () => $$props.panels[$.get(active)]);
			$.append($$anchor, fragment_3);
		};

		var alternate_1 = ($$anchor) => {
			var fragment_4 = $.comment();
			var node_6 = $.first_child(fragment_4);

			$.snippet(node_6, () => $$props.panel ?? $.noop, () => $.get(active));
			$.append($$anchor, fragment_4);
		};

		$.if(node, ($$render) => {
			if (allPanels()) $$render(consequent_1); else if ($$props.panels?.[$.get(active)] !== undefined) $$render(consequent_2, 1); else $$render(alternate_1, -1);
		});
	}

	$.reset(div_1);

	var node_7 = $.sibling(div_1, 2);

	{
		var consequent_3 = ($$anchor) => {
			var fragment_5 = root_2();
			var button = $.first_child(fragment_5);
			var button_1 = $.sibling(button, 2);
			var div_3 = $.sibling(button_1, 2);

			$.each(div_3, 23, () => $.get(slides), (slide) => slide.key, ($$anchor, slide, index) => {
				var button_2 = root_1();
				let classes;

				$.template_effect(() => {
					classes = $.set_class(button_2, 1, 'wx-carousel-dot svelte-a2ldm', null, classes, { 'is-active': $.get(index) === $.get(active) });
					$.set_attribute(button_2, 'aria-label', $.get(slide).title === "" ? `第 ${$.get(index) + 1} 张` : $.get(slide).title);
					$.set_attribute(button_2, 'aria-current', $.get(index) === $.get(active) ? "true" : undefined);
					$.set_attribute(button_2, 'data-carousel-dot', $.get(index));
				});

				$.delegated('click', button_2, () => go($.get(index)));
				$.append($$anchor, button_2);
			});

			$.reset(div_3);
			$.delegated('click', button, () => go($.get(active) - 1));
			$.delegated('click', button_1, () => go($.get(active) + 1));
			$.append($$anchor, fragment_5);
		};

		$.if(node_7, ($$render) => {
			if ($.get(slides).length > 1) $$render(consequent_3);
		});
	}

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click']);
