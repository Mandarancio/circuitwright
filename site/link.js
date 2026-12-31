// What is pointed at in one view is lit in all three, as in the application.
const demo = document.querySelector(".demo");
const nameOf = (element) => {
  const thing = element.closest?.("[data-on], [data-part], [data-net]");
  return thing && (thing.dataset.on ?? thing.dataset.part ?? thing.dataset.net);
};
let kept = null;

function light(name) {
  for (const thing of demo.querySelectorAll("[data-on], [data-part], [data-net]")) {
    const { on, part, net } = thing.dataset;
    thing.classList.toggle("lit", name != null && [on, part, net].includes(name));
  }
  demo.classList.toggle("lighting", name != null);
}

demo.addEventListener("pointerover", (event) => light(nameOf(event.target) ?? kept));
demo.addEventListener("pointerleave", () => light(kept));
demo.addEventListener("focusin", (event) => light(nameOf(event.target)));
demo.addEventListener("focusout", () => light(kept));
demo.addEventListener("click", (event) => {
  const name = nameOf(event.target);
  kept = name === kept ? null : name;
  light(kept);
});
