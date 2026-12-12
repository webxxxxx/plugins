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
	'current',
	'direction',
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

var root = $.from_html(`<span class="wx-step-description svelte-xqjhwn"> </span>`);
var root_1 = $.from_html(`<span class="wx-step-line svelte-xqjhwn" aria-hidden="true"></span>`);
var root_2 = $.from_html(`<li class="wx-step svelte-xqjhwn"><button type="button" class="wx-step-button svelte-xqjhwn"><span class="wx-step-index svelte-xqjhwn" aria-hidden="true"> </span> <span class="wx-step-text svelte-xqjhwn"><span class="wx-step-title svelte-xqjhwn"> </span> <!></span></button> <!></li>`);
var root_3 = $.from_html(`<ol></ol>`);

export default function Stepper($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		current = $.prop($$props, 'current', 15, 0),
		direction = $.prop($$props, 'direction', 3, "horizontal"),
		rest = $.rest_props($$props, rest_excludes);

	const steps = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((entry) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;

			return [
				{
					title: typeof record.title === "string" ? record.title : "步骤",
					description: typeof record.description === "string" ? record.description : ""
				}
			];
		});
	});

	const active = $.derived(() => $.get(steps).length === 0
		? 0
		: Math.min(Math.max(0, Math.trunc(current())), $.get(steps).length - 1));

	function select(index) {
		if (index === $.get(active)) return;

		current(index);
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

	var ol = root_3();

	$.attribute_effect(
		ol,
		($0) => ({
			...rest,
			class: 'wx-stepper',
			'data-direction': direction(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-xqjhwn'
	);

	$.each(ol, 21, () => $.get(steps), $.index, ($$anchor, step, index) => {
		var li = root_2();
		var button = $.child(li);
		var span = $.child(button);
		var text = $.only_child(span, true);
		var span_1 = $.sibling(span, 2);
		var span_2 = $.child(span_1);
		var text_1 = $.only_child(span_2, true);
		var node = $.sibling(span_2, 2);

		{
			var consequent = ($$anchor) => {
				var span_3 = root();
				var text_2 = $.only_child(span_3, true);

				$.template_effect(() => $.set_text(text_2, $.get(step).description));
				$.append($$anchor, span_3);
			};

			$.if(node, ($$render) => {
				if ($.get(step).description) $$render(consequent);
			});
		}

		$.reset(span_1);
		$.reset(button);

		var node_1 = $.sibling(button, 2);

		{
			var consequent_1 = ($$anchor) => {
				var span_4 = root_1();

				$.append($$anchor, span_4);
			};

			$.if(node_1, ($$render) => {
				if (index < $.get(steps).length - 1) $$render(consequent_1);
			});
		}

		$.reset(li);

		$.template_effect(() => {
			$.set_attribute(li, 'data-state', index < $.get(active)
				? "done"
				: index === $.get(active) ? "active" : "pending");

			$.set_attribute(button, 'aria-current', index === $.get(active) ? "step" : undefined);
			$.set_text(text, index < $.get(active) ? "✓" : index + 1);
			$.set_text(text_1, $.get(step).title);
		});

		$.delegated('click', button, () => select(index));
		$.append($$anchor, li);
	});

	$.reset(ol);
	$.append($$anchor, ol);
	$.pop();
}

$.delegate(['click']);
